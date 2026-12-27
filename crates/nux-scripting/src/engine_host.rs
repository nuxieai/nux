//! Host-owned `ScriptVm` adapter bridging `nux-scripting` into
//! `nux-engine`'s [`nux_engine::ExternalScriptBackend`] seam.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use nux_render_api::{Factory, GpuCanvasShaderProvenance};

use crate::vm::luau_audio_processor_engine::{AudioProcessorMixer, ProcessorFormat};
use crate::vm::{ScriptExecutionLimits, ScriptVm};
use crate::{ScriptError, ScriptInstance, ScriptViewModel};

impl nux_engine::ExternalAudioProcessorHost for AudioProcessorMixer {
    fn active_lane_count(&self) -> usize {
        AudioProcessorMixer::active_lane_count(self)
    }

    fn render_interleaved(
        &self,
        out: &mut [f32],
        frames: usize,
        channels: usize,
        sample_rate: u32,
    ) -> usize {
        AudioProcessorMixer::render_interleaved(self, out, frames, channels, sample_rate)
    }

    fn render_planar(
        &self,
        channels: &mut [&mut [f32]],
        frames: usize,
        sample_rate: u32,
    ) -> usize {
        AudioProcessorMixer::render_planar(self, channels, frames, sample_rate)
    }

    fn configure_format(&self, sample_rate: u32, channels: u32, max_frames: u32) {
        AudioProcessorMixer::configure_format(self, sample_rate, channels, max_frames);
    }

    fn set_offline(&self, enabled: bool, sample_rate: u32, channels: u32, max_frames: u32) {
        AudioProcessorMixer::set_offline(
            self,
            enabled,
            ProcessorFormat {
                sample_rate,
                channels,
                max_frames,
            },
        );
    }

    fn set_offline_frame(&self, frame: u64) {
        AudioProcessorMixer::set_offline_frame(self, frame);
    }

    fn stop_all(&self) {
        AudioProcessorMixer::stop_all(self);
    }
}

struct Scene3dAudioScopeImpl {
    owner: crate::vm::lua_audio_processors::ProcessorOwner,
    mixer: Arc<AudioProcessorMixer>,
}

impl nux_engine::Scene3dAudioScope for Scene3dAudioScopeImpl {
    fn poll(&mut self) {
        let _ = self.owner.poll_standalone();
        self.mixer.drain_retired();
    }

    fn dispose(&mut self) {
        self.owner.dispose();
        self.mixer.drain_retired();
    }
}

struct EngineAudioProcessorInstaller {
    modules: Rc<RefCell<BTreeMap<String, Arc<[u8]>>>>,
    mixer: Arc<AudioProcessorMixer>,
    shared_budget: Arc<crate::vm::luau_audio_shared::SharedBudget>,
    memory_limit: usize,
}

impl nux_engine::ExternalAudioProcessorInstaller for EngineAudioProcessorInstaller {
    fn register_module(&self, name: &str, raw_bytecode: &[u8]) {
        if name.is_empty() || raw_bytecode.is_empty() {
            return;
        }
        if let Ok(mut map) = self.modules.try_borrow_mut() {
            map.insert(name.to_owned(), Arc::from(raw_bytecode));
        }
    }

    fn install_on_scene3d_vm(
        &self,
        vm: &mut nux_luau_vm::Vm,
    ) -> std::result::Result<Box<dyn nux_engine::Scene3dAudioScope>, nux_engine::ScriptError> {
        let owner = crate::vm::lua_audio_processors::install_audio_global_for_scene3d(
            vm,
            Rc::clone(&self.modules),
            Arc::clone(&self.mixer),
            Arc::clone(&self.shared_budget),
            self.memory_limit,
        )
        .map_err(|e| nux_engine::ScriptError::VmInit(e.to_string()))?;
        Ok(Box::new(Scene3dAudioScopeImpl {
            owner,
            mixer: Arc::clone(&self.mixer),
        }))
    }

    fn mixer(&self) -> Arc<dyn nux_engine::ExternalAudioProcessorHost> {
        Arc::clone(&self.mixer) as Arc<dyn nux_engine::ExternalAudioProcessorHost>
    }
}

#[cfg(any(feature = "apple-authored-msl", feature = "android-authored-wgsl"))]
#[allow(unsafe_code)]
fn mint_shader_provenance(
    native_shaders_are_authorized: bool,
    type_name: &str,
    payload: Option<&[u8]>,
) -> Option<nux_render_api::GpuCanvasShaderProvenance> {
    if !native_shaders_are_authorized || type_name != "ShaderAsset" {
        return None;
    }
    let payload = payload?;
    use sha2::{Digest as _, Sha256};

    let artifact_size = u64::try_from(payload.len()).ok()?;
    let artifact_sha256 = Sha256::digest(payload).into();
    // SAFETY: the dedicated native-shader capability and non-zero execution
    // policy admitted this exact imported artifact as trusted exporter output.
    // `payload` is owned by that decoded file; no safe caller-provided boolean
    // can mint or retarget this proof.
    Some(unsafe {
        nux_render_api::GpuCanvasShaderProvenance::for_verified_artifact_digest_unchecked(
            artifact_size,
            artifact_sha256,
        )
    })
}

#[cfg(not(any(feature = "apple-authored-msl", feature = "android-authored-wgsl")))]
fn mint_shader_provenance(
    _native_shaders_are_authorized: bool,
    _type_name: &str,
    _payload: Option<&[u8]>,
) -> Option<nux_render_api::GpuCanvasShaderProvenance> {
    None
}

struct StringSlotMap<V> {
    index: HashMap<String, u32>,
    slots: Vec<Option<V>>,
    free: Vec<u32>,
}

impl<V> StringSlotMap<V> {
    fn new() -> Self {
        Self {
            index: HashMap::new(),
            slots: Vec::new(),
            free: Vec::new(),
        }
    }

    fn contains_key(&self, key: &str) -> bool {
        self.index.contains_key(key)
    }

    fn get(&self, key: &str) -> Option<&V> {
        let slot = *self.index.get(key)?;
        let idx = usize::try_from(slot).ok()?;
        self.slots.get(idx)?.as_ref()
    }

    fn insert(&mut self, key: String, value: V) {
        if let Some(&slot) = self.index.get(&key)
            && let Ok(idx) = usize::try_from(slot)
            && let Some(cell) = self.slots.get_mut(idx)
        {
            *cell = Some(value);
            return;
        }
        if let Some(slot) = self.free.pop()
            && let Ok(idx) = usize::try_from(slot)
            && let Some(cell) = self.slots.get_mut(idx)
        {
            *cell = Some(value);
            self.index.insert(key, slot);
            return;
        }
        if let Ok(slot) = u32::try_from(self.slots.len()) {
            self.slots.push(Some(value));
            self.index.insert(key, slot);
        }
    }

    fn remove(&mut self, key: &str) -> Option<V> {
        let slot = self.index.remove(key)?;
        let idx = usize::try_from(slot).ok()?;
        let prev = self.slots.get_mut(idx)?.take();
        if prev.is_some() {
            self.free.push(slot);
        }
        prev
    }

    fn iter(&self) -> impl Iterator<Item = (&str, &V)> + '_ {
        self.index.iter().filter_map(|(k, &slot)| {
            let idx = usize::try_from(slot).ok()?;
            let v = self.slots.get(idx)?.as_ref()?;
            Some((k.as_str(), v))
        })
    }
}

/// Host-owned `ScriptVm` backing [`nux_engine::ExternalScriptBackend`] for
/// `nux-engine` `EngineFile` / `EnginePlayer` surfaces (including GPU Canvas Ore,
/// trusted native Metal MSL / Android Vulkan WGSL shaders, and `Input<Artboard>`).
pub struct EngineScriptHost {
    vm: Option<Rc<ScriptVm>>,
    execution_limits: ScriptExecutionLimits,
    bound_render_context: Option<nux_render_api::PersistentFactoryContext>,
    /// Stack of `factory.persistent_context()` snapshots captured from the active
    /// `&mut dyn Factory` passed into `draw(...)` so nested draw-time component
    /// instantiation verifies against the live draw factory without re-borrowing
    /// the outer `Rc<RefCell<Box<dyn Factory>>>`.
    active_draw_contexts: Rc<RefCell<Vec<Option<nux_render_api::PersistentFactoryContext>>>>,
    pixel_ratio: std::cell::Cell<f32>,
    image_decoder: RefCell<Option<Arc<dyn crate::ScriptImageDecoder>>>,
    shaders: StringSlotMap<(Vec<u8>, Option<GpuCanvasShaderProvenance>)>,
    programs: StringSlotMap<crate::vm::ScriptProgram>,
    pending_scripts: StringSlotMap<Vec<u8>>,
    /// Signed envelopes of pure utility modules accepted before `<canvas>` VM
    /// boot (in registration order) so `ensure_vm` replays them into `_MODULES`.
    utility_module_envelopes: Vec<(String, Vec<u8>)>,
    audio_processor_modules: Rc<RefCell<BTreeMap<String, Arc<[u8]>>>>,
}

struct ActiveDrawContextGuard {
    stack: Rc<RefCell<Vec<Option<nux_render_api::PersistentFactoryContext>>>>,
}

impl Drop for ActiveDrawContextGuard {
    fn drop(&mut self) {
        self.stack.borrow_mut().pop();
    }
}

impl EngineScriptHost {
    pub fn new() -> Self {
        Self::new_with_execution_limits(ScriptExecutionLimits::new())
    }

    pub fn new_with_execution_limits(execution_limits: ScriptExecutionLimits) -> Self {
        Self {
            vm: None,
            execution_limits,
            bound_render_context: None,
            active_draw_contexts: Rc::new(RefCell::new(Vec::new())),
            pixel_ratio: std::cell::Cell::new(1.0),
            image_decoder: RefCell::new(None),
            shaders: StringSlotMap::new(),
            programs: StringSlotMap::new(),
            pending_scripts: StringSlotMap::new(),
            utility_module_envelopes: Vec::new(),
            audio_processor_modules: Rc::new(RefCell::new(BTreeMap::new())),
        }
    }

    fn upsert_utility_module_envelope(&mut self, name: &str, bytes: Vec<u8>) {
        self.utility_module_envelopes
            .retain(|(existing, _)| existing != name);
        self.utility_module_envelopes
            .push((name.to_owned(), bytes));
    }

    fn remove_utility_module_envelope(&mut self, name: &str) {
        self.utility_module_envelopes
            .retain(|(existing, _)| existing != name);
    }

    fn record_audio_processor_module(
        &self,
        name: &str,
        raw_bytecode: &[u8],
    ) -> std::result::Result<(), ScriptError> {
        if name.is_empty() || raw_bytecode.is_empty() {
            return Ok(());
        }
        let arc: Arc<[u8]> = Arc::from(raw_bytecode);
        let mut map = self.audio_processor_modules.try_borrow_mut().map_err(|_| {
            ScriptError::new(format!(
                "failed to register audio processor module '{name}': module registry is mutably borrowed"
            ))
        })?;
        map.insert(name.to_owned(), arc);
        Ok(())
    }

    fn push_active_draw_context(
        &self,
        ctx: Option<nux_render_api::PersistentFactoryContext>,
    ) -> ActiveDrawContextGuard {
        self.active_draw_contexts.borrow_mut().push(ctx);
        ActiveDrawContextGuard {
            stack: Rc::clone(&self.active_draw_contexts),
        }
    }

    fn active_draw_context(&self) -> Option<Option<nux_render_api::PersistentFactoryContext>> {
        self.active_draw_contexts.borrow().last().cloned()
    }

    /// Returns `true` when the `<canvas>` `ScriptVm` has been initialized.
    pub fn has_canvas_vm(&self) -> bool {
        self.vm.is_some()
    }

    /// Return the current display pixel ratio reported by `context:pixelRatio()`.
    pub fn pixel_ratio(&self) -> f32 {
        self.pixel_ratio.get()
    }

    /// Update the display pixel ratio reported by `context:pixelRatio()`.
    pub fn set_pixel_ratio(&self, ratio: f32) {
        let clamped = if ratio.is_finite() && ratio > 0.0 {
            ratio.clamp(0.5, 4.0)
        } else {
            1.0
        };
        self.pixel_ratio.set(clamped);
        if let Some(vm) = self.vm.as_ref() {
            vm.set_pixel_ratio(clamped);
        }
    }

    /// Install or clear a host-provided [`crate::ScriptImageDecoder`]
    /// backing Luau `context:decodeImage(buf)` on this host's script VM.
    ///
    /// Passing `None` restores the default built-in decoder
    /// (`nux_image_codec::decode_image_rgba`). May be called before or after
    /// the script VM is lazily initialized.
    pub fn set_image_decoder(&self, decoder: Option<Arc<dyn crate::ScriptImageDecoder>>) {
        if let Ok(mut slot) = self.image_decoder.try_borrow_mut() {
            *slot = decoder.clone();
        }
        if let Some(vm) = self.vm.as_ref() {
            vm.set_image_decoder(decoder);
        }
    }

    /// Returns `true` when this host's script VM has pending async work (such as
    /// in-flight `context:decodeImage` promises).
    pub fn has_pending_async_work(&self) -> bool {
        self.vm
            .as_ref()
            .is_some_and(|vm| crate::ScriptingVm::has_pending_async_work(vm.as_ref()))
    }

    /// Drives the global async work pool (up to 32 callbacks) and settles any
    /// completed promises (such as `context:decodeImage`) on this host's script
    /// VM. Returns `true` if any promise settled.
    pub fn poll_async_work(&self) -> std::result::Result<bool, ScriptError> {
        let Some(vm) = self.vm.as_ref() else {
            return Ok(false);
        };
        let _ = crate::rive_poll_async_work(32);
        crate::ScriptingVm::poll_async_work(vm.as_ref())
    }

    /// Validate and register or replace a portable (non-native) WGSL shader asset
    /// by exact `name`, revoking any prior native provenance on `name`.
    #[allow(unsafe_code)]
    pub fn register_portable_shader(
        &mut self,
        name: &str,
        bytes: &[u8],
    ) -> std::result::Result<(), ScriptError> {
        // SAFETY: `authorize_native_shader` is `false`, so only portable WGSL is permitted.
        unsafe { self.register_shader(name, bytes, false) }
    }

    /// Validate and register or replace a shader asset by exact `name`.
    /// When `authorize_native_shader` is `true`, the caller asserts exporter
    /// provenance for these exact enveloped RSTB bytes; when `false`, any
    /// prior native provenance on `name` is revoked without affecting siblings.
    /// If neutral RSTB decode fails, any prior registration for `name` is left intact.
    ///
    /// # Safety
    /// Setting `authorize_native_shader = true` asserts that `bytes` were
    /// produced by a trusted exporter for this exact target platform.
    #[allow(unsafe_code)]
    pub unsafe fn register_shader(
        &mut self,
        name: &str,
        bytes: &[u8],
        authorize_native_shader: bool,
    ) -> std::result::Result<(), ScriptError> {
        ScriptVm::validate_gpu_canvas_shader_asset(name, bytes)?;
        let provenance =
            mint_shader_provenance(authorize_native_shader, "ShaderAsset", Some(bytes));
        if let Some(vm) = self.vm.as_ref() {
            vm.upsert_gpu_canvas_shader_asset(name, bytes, provenance.clone())?;
        }
        self.shaders
            .insert(name.to_owned(), (bytes.to_vec(), provenance));
        Ok(())
    }

    fn ensure_vm(&mut self, factory: &mut dyn Factory) -> std::result::Result<(), ScriptError> {
        let candidate = self.validate_render_factory(factory)?;
        if let Some(vm) = self.vm.as_ref() {
            vm.install_render_factory(factory)?;
            return Ok(());
        }
        let vm = ScriptVm::new_with_execution_limits(self.execution_limits)
            .map_err(|e| ScriptError::new(e.to_string()))?;
        vm.set_pixel_ratio(self.pixel_ratio.get());
        if let Ok(slot) = self.image_decoder.try_borrow()
            && let Some(decoder) = slot.as_ref()
        {
            vm.set_image_decoder(Some(Arc::clone(decoder)));
        }
        vm.install_render_factory(factory)?;
        for (shader_name, (shader_bytes, provenance)) in self.shaders.iter() {
            vm.upsert_gpu_canvas_shader_asset(shader_name, shader_bytes, provenance.clone())?;
        }
        // Share the exact same `Rc<RefCell<BTreeMap>>` with `<scene3d>` and
        // `EngineAudioProcessorInstaller` so any late `register_module` syncs
        // automatically into an already-booted `<canvas>` `ScriptVm`.
        vm.set_audio_processor_modules(Rc::clone(&self.audio_processor_modules));
        for (module_name, envelope_bytes) in &self.utility_module_envelopes {
            vm.register_module(module_name, envelope_bytes)
                .map_err(|e| ScriptError::new(e.to_string()))?;
        }
        self.bound_render_context = Some(candidate);
        self.vm = Some(Rc::new(vm));
        Ok(())
    }

    fn compile_pending_script(
        &mut self,
        name: &str,
        factory: &mut dyn Factory,
    ) -> std::result::Result<crate::vm::ScriptProgram, ScriptError> {
        if !self.pending_scripts.contains_key(name) {
            return Err(ScriptError::new(format!(
                "missing registered script '{name}'"
            )));
        }
        self.ensure_vm(factory)?;
        let vm = self
            .vm
            .as_ref()
            .ok_or_else(|| ScriptError::new("script VM unavailable"))?;
        let bytes = self
            .pending_scripts
            .get(name)
            .ok_or_else(|| ScriptError::new(format!("missing registered script '{name}'")))?;
        let program = vm.register_protocol_script_with_factory(name, bytes, factory)?;
        self.pending_scripts.remove(name);
        self.programs.insert(name.to_owned(), program.clone());
        Ok(program)
    }

    fn validate_render_factory(
        &self,
        factory: &mut dyn Factory,
    ) -> std::result::Result<nux_render_api::PersistentFactoryContext, ScriptError> {
        let candidate = factory.persistent_context().ok_or_else(|| {
            ScriptError::new("scripted files require a PersistentFactory renderer context")
        })?;
        if let Some(current) = self.bound_render_context.as_ref()
            && current.identity() != candidate.identity()
        {
            return Err(ScriptError::new(
                "scripting VM is already bound to a different persistent render context",
            ));
        }
        Ok(candidate)
    }

    /// Validate a `SignedContent`-enveloped script module and register it under `name`.
    ///
    /// Uses zero-VM structural bytecode inspection to reject invalid envelopes/bytecode
    /// immediately and to avoid booting the `<canvas>` `ScriptVm` for `<scene3d>`
    /// controllers or pure factory-closure modules until a `<canvas>` node actually
    /// instantiates them. Fails without mutating `self.programs`, `self.pending_scripts`,
    /// or `self.shaders` if validation fails.
    pub fn register_script(
        &mut self,
        name: &str,
        bytes: &[u8],
        factory: &mut dyn Factory,
    ) -> std::result::Result<(), ScriptError> {
        let candidate_context = self.validate_render_factory(factory)?;
        let summary = nux_engine::scene3d::Scene3dTable::inspect_enveloped_script_bytecode(bytes)
            .map_err(|e| ScriptError::new(format!("ScriptAsset '{name}': {e}")))?;
        let raw_bytecode = nux_engine::scene3d::Scene3dTable::decode_script_bytecode_slice(bytes);

        // 1. Pure factory closure (`return function(...) ... end`) that fits
        //    within the hardened VM load-heap ceiling without import-keyed
        //    table templates: module scope has zero global accesses or side
        //    effects and unconditionally returns a function. Keep the bytecode
        //    pending so `<canvas>` nodes compile it lazily on demand (including
        //    scripts that guard optional 3D globals like `if Quat ~= nil`),
        //    without booting `<canvas>` `ScriptVm` upfront for `<scene3d>`
        //    controllers.
        if summary.main_returns_pure_closure && summary.fits_hardened_vm_zero_boot_for_name(name) {
            self.bound_render_context = Some(candidate_context);
            self.programs.remove(name);
            self.remove_utility_module_envelope(name);
            self.pending_scripts.insert(name.to_owned(), bytes.to_vec());
            self.record_audio_processor_module(name, raw_bytecode)?;
            return Ok(());
        }

        // 2. Non-trivial module scope whose top-level main proto unconditionally
        //    indexes a Scene3D-exclusive global (`Quat.*` / `Mesh3D.*`) before
        //    any branch or call: proven to fail in `<canvas>` `ScriptVm`, so try
        //    Scene3D validation first to avoid booting a `<canvas>` VM. Modules
        //    that merely probe `Quat == nil` or execute side effects first stay
        //    on the `<canvas>`-first path so shared canvas VM state is preserved.
        let mut tried_scene3d = false;
        if summary.main_requires_scene3d_at_load {
            tried_scene3d = true;
            if nux_engine::scene3d::Scene3dTable::validate_scene3d_enveloped_module(name, bytes) {
                self.bound_render_context = Some(candidate_context);
                self.programs.remove(name);
                // Proven to fail in `<canvas>` `ScriptVm` (unconditional 3D global
                // indexing at module load); do not enqueue for canvas compilation.
                self.pending_scripts.remove(name);
                self.remove_utility_module_envelope(name);
                self.record_audio_processor_module(name, raw_bytecode)?;
                return Ok(());
            }
        }

        // 2b. Standalone audio processor modules (`{ process = fn, init = fn? }`
        //     without `draw`) and pure utility modules (`require`-able tables)
        //     are validated in an isolated interrupt-bounded processor sandbox
        //     BEFORE booting `<canvas>` `ScriptVm` only when the VM is not yet
        //     booted and static bytecode inspection shows main may return a table.
        //     Non-pure `<canvas>` factory closures skip this step and execute once.
        let probe_interrupts = u64::from(self.execution_limits.max_interrupts_per_callback());
        let probe_memory = self.execution_limits.max_memory_bytes();
        let mut tried_audio_probe = false;
        if self.vm.is_none() && summary.main_may_return_table {
            tried_audio_probe = true;
            let audio_probe = {
                let existing = self
                    .audio_processor_modules
                    .try_borrow()
                    .map(|m| m.clone())
                    .unwrap_or_default();
                crate::vm::luau_audio_processor_engine::probe_module_bytecode(
                    name,
                    raw_bytecode,
                    &existing,
                    probe_interrupts,
                    probe_memory,
                )
            };
            match audio_probe {
                crate::vm::luau_audio_processor_engine::ModuleProbeOutcome::AudioProcessor => {
                    self.bound_render_context = Some(candidate_context);
                    self.programs.remove(name);
                    self.pending_scripts.remove(name);
                    self.remove_utility_module_envelope(name);
                    self.record_audio_processor_module(name, raw_bytecode)?;
                    return Ok(());
                }
                crate::vm::luau_audio_processor_engine::ModuleProbeOutcome::UtilityTable => {
                    self.bound_render_context = Some(candidate_context);
                    self.programs.remove(name);
                    self.pending_scripts.remove(name);
                    self.upsert_utility_module_envelope(name, bytes.to_vec());
                    self.record_audio_processor_module(name, raw_bytecode)?;
                    return Ok(());
                }
                crate::vm::luau_audio_processor_engine::ModuleProbeOutcome::Rejected => {}
            }
        }

        // 3. Non-trivial module scope (or fallback after Scene3D validation failed):
        //    register in `<canvas>` `ScriptVm`, falling back to Scene3D module
        //    validation and isolated audio-processor/utility validation only for
        //    non-`<canvas>` handler/processor/utility tables.
        self.ensure_vm(factory)?;
        let vm = self
            .vm
            .as_ref()
            .ok_or_else(|| ScriptError::new("script VM unavailable"))?;
        match vm.register_protocol_script_with_factory(name, bytes, factory) {
            Ok(program) => {
                self.bound_render_context = Some(candidate_context);
                self.pending_scripts.remove(name);
                self.remove_utility_module_envelope(name);
                self.programs.insert(name.to_owned(), program);
                self.record_audio_processor_module(name, raw_bytecode)?;
                Ok(())
            }
            Err(err) => {
                if !tried_scene3d
                    && nux_engine::scene3d::Scene3dTable::validate_scene3d_enveloped_module(
                        name, bytes,
                    )
                {
                    self.bound_render_context = Some(candidate_context);
                    self.programs.remove(name);
                    self.pending_scripts.remove(name);
                    self.remove_utility_module_envelope(name);
                    self.record_audio_processor_module(name, raw_bytecode)?;
                    return Ok(());
                }
                if !tried_audio_probe && summary.main_may_return_table {
                    let audio_probe = {
                        let existing = self
                            .audio_processor_modules
                            .try_borrow()
                            .map(|m| m.clone())
                            .unwrap_or_default();
                        crate::vm::luau_audio_processor_engine::probe_module_bytecode(
                            name,
                            raw_bytecode,
                            &existing,
                            probe_interrupts,
                            probe_memory,
                        )
                    };
                    match audio_probe {
                        crate::vm::luau_audio_processor_engine::ModuleProbeOutcome::AudioProcessor => {
                            self.bound_render_context = Some(candidate_context);
                            self.programs.remove(name);
                            self.pending_scripts.remove(name);
                            self.remove_utility_module_envelope(name);
                            self.record_audio_processor_module(name, raw_bytecode)?;
                            return Ok(());
                        }
                        crate::vm::luau_audio_processor_engine::ModuleProbeOutcome::UtilityTable => {
                            if let Some(vm) = self.vm.as_ref() {
                                vm.register_module(name, bytes)
                                    .map_err(|e| ScriptError::new(e.to_string()))?;
                            }
                            self.bound_render_context = Some(candidate_context);
                            self.programs.remove(name);
                            self.pending_scripts.remove(name);
                            self.upsert_utility_module_envelope(name, bytes.to_vec());
                            self.record_audio_processor_module(name, raw_bytecode)?;
                            return Ok(());
                        }
                        crate::vm::luau_audio_processor_engine::ModuleProbeOutcome::Rejected => {}
                    }
                }
                Err(err)
            }
        }
    }
}

impl Default for EngineScriptHost {
    fn default() -> Self {
        Self::new()
    }
}

/// [`nux_engine::ExternalScriptBackend`] adapter sharing one [`EngineScriptHost`]
/// and retained [`Factory`] across all `EnginePlayer` occurrences of an `EngineFile`.
pub struct EngineScriptBackend {
    host: Rc<RefCell<EngineScriptHost>>,
    factory: Rc<RefCell<Box<dyn Factory>>>,
    audio_mixer: Arc<AudioProcessorMixer>,
    audio_shared_budget: Arc<crate::vm::luau_audio_shared::SharedBudget>,
    /// True on the root player backend that owns `audio_mixer` and
    /// `audio_shared_budget`; false on borrowed nested `Input<Component>`
    /// sub-scene backends so dropping a nested sub-scene does not close
    /// sibling `<scene3d>` budgets or stop sibling audio lanes.
    owns_audio_shared_budget: bool,
}

impl Drop for EngineScriptBackend {
    fn drop(&mut self) {
        if self.owns_audio_shared_budget {
            self.audio_mixer.stop_all();
            self.audio_shared_budget.close();
        }
    }
}

enum ActiveFactoryContext {
    Persistent(nux_render_api::PersistentFactoryContext),
    UnborrowedNonPersistent,
}

fn resolve_active_factory_context(
    host: &Rc<RefCell<EngineScriptHost>>,
    factory: &Rc<RefCell<Box<dyn Factory>>>,
) -> std::result::Result<ActiveFactoryContext, nux_engine::ScriptError> {
    if let Ok(f) = factory.try_borrow() {
        return Ok(match f.persistent_context() {
            Some(ctx) => ActiveFactoryContext::Persistent(ctx),
            None => ActiveFactoryContext::UnborrowedNonPersistent,
        });
    }
    match host.borrow().active_draw_context() {
        Some(Some(ctx)) => Ok(ActiveFactoryContext::Persistent(ctx)),
        Some(None) => Err(nux_engine::ScriptError::Runtime(
            "scripted files require a PersistentFactory renderer context".to_owned(),
        )),
        None => Err(nux_engine::ScriptError::Runtime(
            "cannot verify scripting renderer context while factory is mutably borrowed outside draw"
                .to_owned(),
        )),
    }
}

impl EngineScriptBackend {
    pub fn new(
        host: Rc<RefCell<EngineScriptHost>>,
        factory: Rc<RefCell<Box<dyn Factory>>>,
    ) -> Self {
        Self::new_with_audio_mixer(host, factory, Arc::new(AudioProcessorMixer::new()))
    }

    pub fn new_with_audio_mixer(
        host: Rc<RefCell<EngineScriptHost>>,
        factory: Rc<RefCell<Box<dyn Factory>>>,
        audio_mixer: Arc<AudioProcessorMixer>,
    ) -> Self {
        let budget_cap = host
            .borrow()
            .execution_limits
            .max_memory_bytes()
            .min(crate::vm::luau_audio_shared::DEFAULT_SHARED_BUDGET);
        Self::new_with_audio_resources(
            host,
            factory,
            audio_mixer,
            Arc::new(crate::vm::luau_audio_shared::SharedBudget::new(budget_cap)),
            true,
        )
    }

    fn new_with_audio_resources(
        host: Rc<RefCell<EngineScriptHost>>,
        factory: Rc<RefCell<Box<dyn Factory>>>,
        audio_mixer: Arc<AudioProcessorMixer>,
        audio_shared_budget: Arc<crate::vm::luau_audio_shared::SharedBudget>,
        owns_audio_shared_budget: bool,
    ) -> Self {
        Self {
            host,
            factory,
            audio_mixer,
            audio_shared_budget,
            owns_audio_shared_budget,
        }
    }

    /// Return the per-player host-pull Luau audio processor mixer bound to this backend.
    pub fn audio_mixer(&self) -> Arc<AudioProcessorMixer> {
        Arc::clone(&self.audio_mixer)
    }
}

impl nux_engine::ExternalScriptBackend for EngineScriptBackend {
    fn audio_processor_installer(
        &self,
    ) -> Option<Rc<dyn nux_engine::ExternalAudioProcessorInstaller>> {
        let (modules, memory_limit) = {
            let host = self.host.borrow();
            (
                Rc::clone(&host.audio_processor_modules),
                host.execution_limits.max_memory_bytes(),
            )
        };
        Some(Rc::new(EngineAudioProcessorInstaller {
            modules,
            mixer: Arc::clone(&self.audio_mixer),
            shared_budget: Arc::clone(&self.audio_shared_budget),
            memory_limit,
        }))
    }

    fn poll_audio(&mut self) {
        if let Ok(host) = self.host.try_borrow()
            && let Some(vm) = host.vm.as_ref()
        {
            let _ = vm.poll_audio_processors();
        }
        self.audio_mixer.drain_retired();
    }

    fn begin_render_frame(&mut self) {
        if let Ok(host) = self.host.try_borrow()
            && host
                .active_draw_contexts
                .try_borrow()
                .is_ok_and(|stack| stack.is_empty())
            && let Some(vm) = host.vm.as_ref()
        {
            vm.advance_render_frame();
        }
    }
    fn instantiate(
        &mut self,
        asset_id: u32,
        name: &str,
        bytecode: &[u8],
        protocol: nux_engine::ScriptProtocol,
    ) -> std::result::Result<Box<dyn nux_engine::ExternalScriptInstance>, nux_engine::ScriptError>
    {
        self.instantiate_with_context(asset_id, name, bytecode, protocol, 0.0, 0.0, 1.0)
    }

    fn instantiate_with_context(
        &mut self,
        _asset_id: u32,
        name: &str,
        _bytecode: &[u8],
        protocol: nux_engine::ScriptProtocol,
        width: f32,
        height: f32,
        pixel_ratio: f32,
    ) -> std::result::Result<Box<dyn nux_engine::ExternalScriptInstance>, nux_engine::ScriptError>
    {
        let (vm, program) = {
            let existing = {
                let host = self.host.borrow();
                host.set_pixel_ratio(pixel_ratio);
                match (host.vm.as_ref(), host.programs.get(name)) {
                    (Some(vm), Some(program)) => Some((Rc::clone(vm), program.clone())),
                    _ => None,
                }
            };
            if let Some(pair) = existing {
                pair
            } else {
                if !self.host.borrow().pending_scripts.contains_key(name) {
                    return Err(nux_engine::ScriptError::Runtime(format!(
                        "missing registered script '{name}'"
                    )));
                }
                let active = resolve_active_factory_context(&self.host, &self.factory)?;
                let mut host = self.host.borrow_mut();
                host.set_pixel_ratio(pixel_ratio);
                let program = match active {
                    ActiveFactoryContext::Persistent(mut ctx) => {
                        host.compile_pending_script(name, &mut ctx)
                    }
                    ActiveFactoryContext::UnborrowedNonPersistent => {
                        let mut factory = self.factory.borrow_mut();
                        host.compile_pending_script(name, factory.as_mut())
                    }
                }
                .map_err(|e| nux_engine::ScriptError::Runtime(e.to_string()))?;
                let vm = host.vm.as_ref().map(Rc::clone).ok_or_else(|| {
                    nux_engine::ScriptError::VmInit("script VM not initialized".into())
                })?;
                (vm, program)
            }
        };
        let mut script_host = crate::NoopScriptHost;
        let _audio_scope = vm.enter_audio_mixer_scope(Arc::clone(&self.audio_mixer));
        // Release `self.factory` before invoking Luau so nested `Input<Component>`
        // artboards that instantiate child scripts never re-borrow `self.factory`.
        let inner = match resolve_active_factory_context(&self.host, &self.factory)? {
            ActiveFactoryContext::Persistent(mut ctx) => vm
                .instantiate_registered_script_with_factory_and_size(
                    &program,
                    &mut script_host,
                    &mut ctx,
                    width,
                    height,
                )
                .map_err(map_engine_script_error)?,
            ActiveFactoryContext::UnborrowedNonPersistent => {
                let mut factory = self.factory.borrow_mut();
                vm.instantiate_registered_script_with_factory_and_size(
                    &program,
                    &mut script_host,
                    factory.as_mut(),
                    width,
                    height,
                )
                .map_err(map_engine_script_error)?
            }
        };
        Ok(Box::new(EngineScriptInstanceAdapter {
            inner,
            protocol,
            host: Rc::clone(&self.host),
            factory: Rc::clone(&self.factory),
            audio_mixer: Arc::clone(&self.audio_mixer),
            audio_shared_budget: Arc::clone(&self.audio_shared_budget),
            pixel_ratio,
            nested_haptics: Rc::new(RefCell::new(NestedArtboardHaptics::new())),
            nested_subscenes: Rc::new(RefCell::new(Vec::new())),
        }))
    }
}

/// Two-level ordered `(u64, u64) -> u32` index backed solely by `BTreeMap<u64, u32>`,
/// avoiding a separate `BTreeMap<(u64, u64), u32>` monomorphization while preserving
/// exact lexicographical `(scope_id, owner_id)` order and O(log N) operations.
#[derive(Default)]
struct PairU64Index {
    outer: BTreeMap<u64, u32>,
    inners: Vec<BTreeMap<u64, u32>>,
    len: usize,
}

impl PairU64Index {
    fn new() -> Self {
        Self::default()
    }

    fn len(&self) -> usize {
        self.len
    }

    fn clear(&mut self) {
        self.outer.clear();
        self.inners.clear();
        self.len = 0;
    }

    fn get(&self, key: (u64, u64)) -> Option<u32> {
        let &bi = self.outer.get(&key.0)?;
        self.inners.get(bi as usize)?.get(&key.1).copied()
    }

    fn insert(&mut self, key: (u64, u64), val: u32) {
        if let Some(&bi) = self.outer.get(&key.0)
            && let Some(inner) = self.inners.get_mut(bi as usize)
        {
            if inner.insert(key.1, val).is_none() {
                self.len = self.len.saturating_add(1);
            }
            return;
        }
        if let Ok(bi) = u32::try_from(self.inners.len()) {
            let mut inner = BTreeMap::new();
            inner.insert(key.1, val);
            self.inners.push(inner);
            self.outer.insert(key.0, bi);
            self.len = self.len.saturating_add(1);
        }
    }

    fn into_ordered_entries(mut self) -> Vec<((u64, u64), u32)> {
        let mut out = Vec::with_capacity(self.len);
        for (hi, bi) in self.outer {
            if let Some(inner) = self.inners.get_mut(bi as usize) {
                for (lo, val) in std::mem::take(inner) {
                    out.push(((hi, lo), val));
                }
            }
        }
        out
    }
}

/// Bounded O(1)-per-owner coalescing sink for nested `Input<Component>`
/// sub-scene haptic commands and scope teardown drops.
///
/// Keeps `stopped_owners` and `dropped_scopes` separate from `pending_plays`
/// (which tracks insertion sequence via `next_seq`) so forwarded stops are O(1)
/// without linear rescans, never reorder relative plays between owners, and
/// dropping many scopes avoids O(N²) rescans.
struct NestedArtboardHaptics {
    next_scope_id: u64,
    next_seq: u64,
    pending_prepare: Option<u64>,
    dropped_scopes: BTreeMap<u64, u32>,
    stopped_owners: PairU64Index,
    pending_play_index: PairU64Index,
    pending_play_slots: Vec<Option<(u64, nux_engine::EngineHapticCommand)>>,
    pending_play_free: Vec<u32>,
}

impl NestedArtboardHaptics {
    fn new() -> Self {
        Self {
            next_scope_id: 1,
            next_seq: 0,
            pending_prepare: None,
            dropped_scopes: BTreeMap::new(),
            stopped_owners: PairU64Index::new(),
            pending_play_index: PairU64Index::new(),
            pending_play_slots: Vec::new(),
            pending_play_free: Vec::new(),
        }
    }

    fn alloc_scope_id(&mut self) -> u64 {
        let id = self.next_scope_id;
        self.next_scope_id = self.next_scope_id.wrapping_add(1).max(1);
        id
    }

    fn push_command(&mut self, scope_id: u64, command: nux_engine::EngineHapticCommand) {
        match &command.kind {
            nux_engine::EngineHapticCommandKind::Prepare => {
                self.pending_prepare = Some(scope_id);
            }
            nux_engine::EngineHapticCommandKind::Stop { owner_id } => {
                let key = (scope_id, *owner_id);
                self.stopped_owners.insert(key, 0);
                // Tombstone the slot instead of removing from the index so
                // `drain_events` clears everything in one pass every frame.
                if let Some(slot) = self.pending_play_index.get(key)
                    && let Ok(idx) = usize::try_from(slot)
                    && let Some(cell) = self.pending_play_slots.get_mut(idx)
                {
                    *cell = None;
                }
            }
            nux_engine::EngineHapticCommandKind::Preset { owner_id, .. }
            | nux_engine::EngineHapticCommandKind::Pulses { owner_id, .. } => {
                let key = (scope_id, *owner_id);
                if let Some(slot) = self.pending_play_index.get(key)
                    && let Ok(idx) = usize::try_from(slot)
                    && let Some(cell) = self.pending_play_slots.get_mut(idx)
                {
                    let seq = match cell.as_ref() {
                        Some((existing, _)) => *existing,
                        None => {
                            let s = self.next_seq;
                            self.next_seq = self.next_seq.wrapping_add(1);
                            s
                        }
                    };
                    *cell = Some((seq, command));
                    return;
                }
                let seq = self.next_seq;
                self.next_seq = self.next_seq.wrapping_add(1);
                if let Some(slot) = self.pending_play_free.pop()
                    && let Ok(idx) = usize::try_from(slot)
                    && let Some(cell) = self.pending_play_slots.get_mut(idx)
                {
                    *cell = Some((seq, command));
                    self.pending_play_index.insert(key, slot);
                    return;
                }
                if let Ok(slot) = u32::try_from(self.pending_play_slots.len()) {
                    self.pending_play_slots.push(Some((seq, command)));
                    self.pending_play_index.insert(key, slot);
                }
            }
        }
    }

    fn push_scope_dropped(&mut self, scope_id: u64) {
        self.dropped_scopes.insert(scope_id, 0);
    }

    /// Discard all unpublished nested plays/prepares/stops on enclosing callback
    /// fault while preserving `ScopeDropped` teardown notifications.
    fn discard_unpublished_plays(&mut self) {
        self.pending_prepare = None;
        self.stopped_owners.clear();
        self.pending_play_index.clear();
        self.pending_play_slots.clear();
        self.pending_play_free.clear();
    }

    fn drain_events(&mut self) -> Vec<nux_engine::NestedHapticEvent> {
        let dropped_scopes = std::mem::take(&mut self.dropped_scopes);
        let stopped_owners = std::mem::take(&mut self.stopped_owners);
        let pending_play_index = std::mem::take(&mut self.pending_play_index);
        let mut pending_play_slots = std::mem::take(&mut self.pending_play_slots);
        self.pending_play_free.clear();
        let pending_prepare = self
            .pending_prepare
            .take()
            .filter(|sid| !dropped_scopes.contains_key(sid));
        let mut out = Vec::with_capacity(
            dropped_scopes
                .len()
                .saturating_add(usize::from(pending_prepare.is_some()))
                .saturating_add(stopped_owners.len())
                .saturating_add(pending_play_index.len()),
        );
        for &scope_id in dropped_scopes.keys() {
            out.push(nux_engine::NestedHapticEvent::ScopeDropped { scope_id });
        }
        if let Some(scope_id) = pending_prepare {
            out.push(nux_engine::NestedHapticEvent::Command {
                scope_id,
                command: nux_engine::EngineHapticCommand {
                    offset_ms: 0.0,
                    kind: nux_engine::EngineHapticCommandKind::Prepare,
                },
            });
        }
        for ((scope_id, owner_id), _) in stopped_owners.into_ordered_entries() {
            if dropped_scopes.contains_key(&scope_id) {
                continue;
            }
            out.push(nux_engine::NestedHapticEvent::Command {
                scope_id,
                command: nux_engine::EngineHapticCommand {
                    offset_ms: 0.0,
                    kind: nux_engine::EngineHapticCommandKind::Stop { owner_id },
                },
            });
        }
        let mut plays: Vec<(u64, u64, nux_engine::EngineHapticCommand)> = pending_play_index
            .into_ordered_entries()
            .into_iter()
            .filter_map(|((scope_id, _), slot)| {
                if dropped_scopes.contains_key(&scope_id) {
                    return None;
                }
                let idx = usize::try_from(slot).ok()?;
                let (seq, command) = pending_play_slots.get_mut(idx)?.take()?;
                Some((seq, scope_id, command))
            })
            .collect();
        nux_render_api::compact_sort::sort_by_key(&mut plays, |(seq, _, _)| *seq);
        for (_, scope_id, command) in plays {
            out.push(nux_engine::NestedHapticEvent::Command { scope_id, command });
        }
        out
    }
}

struct EngineScriptInstanceAdapter {
    inner: Box<dyn ScriptInstance>,
    protocol: nux_engine::ScriptProtocol,
    host: Rc<RefCell<EngineScriptHost>>,
    factory: Rc<RefCell<Box<dyn Factory>>>,
    audio_mixer: Arc<AudioProcessorMixer>,
    audio_shared_budget: Arc<crate::vm::luau_audio_shared::SharedBudget>,
    pixel_ratio: f32,
    nested_haptics: Rc<RefCell<NestedArtboardHaptics>>,
    /// Weak registry of all `Input<Component>` nested sub-scenes spawned from
    /// this instance (both template artboards and `:instance()` clones) so
    /// unmount and failed `init()` stop child audio processors immediately
    /// without waiting for Luau GC.
    nested_subscenes: Rc<RefCell<Vec<std::rc::Weak<NestedArtboardInner>>>>,
}

fn dispose_nested_subscenes(subscenes: &Rc<RefCell<Vec<std::rc::Weak<NestedArtboardInner>>>>) {
    let live: Vec<Rc<NestedArtboardInner>> = subscenes
        .try_borrow_mut()
        .map(|mut list| list.drain(..).filter_map(|w| w.upgrade()).collect())
        .unwrap_or_default();
    for inner in live {
        if let Ok(mut scene) = inner.scene.try_borrow_mut() {
            scene.dispose_scripts();
        }
    }
}

impl Drop for EngineScriptInstanceAdapter {
    fn drop(&mut self) {
        dispose_nested_subscenes(&self.nested_subscenes);
    }
}

impl EngineScriptInstanceAdapter {
    fn enter_audio_mixer_scope(&self) -> Option<crate::vm::lua_audio_processors::AudioMixerScope> {
        let vm = self.host.try_borrow().ok()?.vm.as_ref().map(Rc::clone)?;
        Some(vm.enter_audio_mixer_scope(Arc::clone(&self.audio_mixer)))
    }
}

fn convert_script_haptic_request(
    req: crate::ScriptHapticRequest,
) -> nux_engine::ScriptHapticRequest {
    match req {
        crate::ScriptHapticRequest::Preset { preset, intensity } => {
            nux_engine::ScriptHapticRequest::Preset { preset, intensity }
        }
        crate::ScriptHapticRequest::Pulses(pulses) => {
            nux_engine::ScriptHapticRequest::Pulses(
                pulses
                    .into_iter()
                    .map(|p| nux_engine::ScriptHapticPulse {
                        at_ms: p.at_ms,
                        duration_ms: p.duration_ms,
                        intensity: p.intensity,
                    })
                    .collect(),
            )
        }
        crate::ScriptHapticRequest::Stop => nux_engine::ScriptHapticRequest::Stop,
    }
}

fn map_engine_script_error(error: ScriptError) -> nux_engine::ScriptError {
    if error.resource_code() == Some(crate::vm::ScriptResourceLimit::Safepoints.code()) {
        nux_engine::ScriptError::BudgetExceeded
    } else {
        nux_engine::ScriptError::Runtime(error.to_string())
    }
}

impl nux_engine::ExternalScriptInstance for EngineScriptInstanceAdapter {
    fn read_number_field(&self, name: &str) -> Option<f64> {
        match self.inner.get_input(name).ok()? {
            crate::ScriptValue::Number(v) => Some(v),
            _ => None,
        }
    }

    fn set_number(&mut self, name: &str, value: f64) {
        let _ = self
            .inner
            .set_input(name, crate::ScriptValue::Number(value));
    }

    fn set_bool(&mut self, name: &str, value: bool) {
        let _ = self
            .inner
            .set_input(name, crate::ScriptValue::Bool(value));
    }

    fn set_string(&mut self, name: &str, value: &str) {
        let _ = self
            .inner
            .set_input(name, crate::ScriptValue::String(value.to_owned()));
    }

    fn set_color(&mut self, name: &str, value: nux_render_api::ColorInt) {
        let _ = self
            .inner
            .set_input(name, crate::ScriptValue::Color(value));
    }

    fn set_artboard(&mut self, name: &str, template: Option<nux_engine::ScriptArtboardTemplate>) {
        self.set_artboard_with_init(name, template, None);
    }

    fn set_artboard_with_init(
        &mut self,
        name: &str,
        template: Option<nux_engine::ScriptArtboardTemplate>,
        init: Option<Rc<dyn Fn(&mut nux_engine::Scene)>>,
    ) {
        if let Some(tpl) = template {
            let _ = self.inner.set_artboard_input(
                name,
                Box::new(EngineScriptArtboard::new(
                    tpl,
                    Rc::clone(&self.host),
                    Rc::clone(&self.factory),
                    Arc::clone(&self.audio_mixer),
                    Arc::clone(&self.audio_shared_budget),
                    init,
                    self.pixel_ratio,
                    Rc::clone(&self.nested_haptics),
                    Rc::clone(&self.nested_subscenes),
                    false,
                )),
            );
        }
    }

    fn set_image(&mut self, name: &str, image: Option<Rc<dyn nux_render_api::RenderImage>>) {
        let _ = self.inner.set_image_input(name, image);
    }

    fn set_video(&mut self, name: &str, video: Option<Rc<RefCell<nux_engine::ScriptVideoBridge>>>) {
        let controller = video.map(|bridge| {
            Rc::new(EngineScriptVideoController { bridge })
                as Rc<dyn crate::ScriptVideoController>
        });
        let _ = self.inner.set_video_controller(name, controller);
    }

    fn call_trigger(&mut self, name: &str) {
        let _audio_scope = self.enter_audio_mixer_scope();
        let mut host = crate::NoopScriptHost;
        let _ = self.inner.call_input_trigger(name, &mut host);
    }

    fn init(&mut self) -> std::result::Result<bool, nux_engine::ScriptError> {
        if !self
            .inner
            .has_method(crate::ScriptMethod::Init)
            .unwrap_or(false)
        {
            return Ok(true);
        }
        let _audio_scope = self.enter_audio_mixer_scope();
        let mut host = crate::NoopScriptHost;
        // Release `self.factory` before invoking `init(self, context)` so scripts
        // calling `self.card:instance()` on a nested `Input<Component>` canvas do not
        // re-borrow `self.factory`.
        let result = match resolve_active_factory_context(&self.host, &self.factory)? {
            ActiveFactoryContext::Persistent(mut ctx) => self
                .inner
                .call_init_with_factory(&mut host, &mut ctx)
                .map_err(map_engine_script_error),
            ActiveFactoryContext::UnborrowedNonPersistent => {
                let mut factory = self.factory.borrow_mut();
                self.inner
                    .call_init_with_factory(&mut host, factory.as_mut())
                    .map_err(map_engine_script_error)
            }
        };
        if !matches!(result, Ok(true)) {
            dispose_nested_subscenes(&self.nested_subscenes);
        }
        result
    }

    fn advance(&mut self, dt: f32) -> std::result::Result<bool, nux_engine::ScriptError> {
        if !self
            .inner
            .has_method(crate::ScriptMethod::Advance)
            .unwrap_or(false)
        {
            return Ok(false);
        }
        let _audio_scope = self.enter_audio_mixer_scope();
        let mut host = crate::NoopScriptHost;
        self.inner
            .call_advance_truthy(dt, &mut host)
            .map_err(map_engine_script_error)
    }

    fn evaluate_condition(&mut self) -> std::result::Result<bool, nux_engine::ScriptError> {
        let _audio_scope = self.enter_audio_mixer_scope();
        let mut host = crate::NoopScriptHost;
        match self
            .inner
            .call_optional_method(crate::ScriptMethod::Evaluate, &[], &mut host)
        {
            Ok(crate::ScriptOptionalMethodResult::Returned(
                crate::ScriptValue::Bool(false) | crate::ScriptValue::Nil,
            ))
            | Ok(crate::ScriptOptionalMethodResult::Missing) => Ok(false),
            Ok(crate::ScriptOptionalMethodResult::Returned(_)) => Ok(true),
            Err(e) => Err(map_engine_script_error(e)),
        }
    }

    fn evaluate_interpolator(
        &mut self,
        factor: f32,
    ) -> std::result::Result<f32, nux_engine::ScriptError> {
        let _audio_scope = self.enter_audio_mixer_scope();
        let mut host = crate::NoopScriptHost;
        match self.inner.call_interpolator(
            crate::ScriptInterpolatorMethod::Interpolate,
            &[factor],
            &mut host,
        ) {
            Ok(crate::ScriptOptionalNumberResult::Returned(v)) => Ok(v),
            Ok(crate::ScriptOptionalNumberResult::Missing) => match self.inner.call_interpolator(
                crate::ScriptInterpolatorMethod::Transform,
                &[factor],
                &mut host,
            ) {
                Ok(crate::ScriptOptionalNumberResult::Returned(v)) => Ok(v),
                Ok(crate::ScriptOptionalNumberResult::Missing) => Ok(factor),
                Err(e) => Err(map_engine_script_error(e)),
            },
            Err(e) => Err(map_engine_script_error(e)),
        }
    }

    fn measure(
        &mut self,
        max_w: f32,
        max_h: f32,
    ) -> std::result::Result<(f32, f32), nux_engine::ScriptError> {
        let _audio_scope = self.enter_audio_mixer_scope();
        let mut host = crate::NoopScriptHost;
        self.inner
            .call_layout_measure(max_w, max_h, &mut host)
            .map(|dims| dims.unwrap_or((0.0, 0.0)))
            .map_err(map_engine_script_error)
    }

    fn resize(&mut self, width: f32, height: f32) {
        self.inner.set_context_size(width, height);
        let _audio_scope = self.enter_audio_mixer_scope();
        let mut host = crate::NoopScriptHost;
        if self.protocol == nux_engine::ScriptProtocol::Layout {
            let args = [
                crate::ScriptValue::Number(f64::from(width)),
                crate::ScriptValue::Number(f64::from(height)),
            ];
            let _ = self
                .inner
                .call_optional_method(crate::ScriptMethod::Resize, &args, &mut host);
        } else {
            let args = [crate::ScriptValue::Vec2 {
                x: width,
                y: height,
            }];
            let _ = self
                .inner
                .call_optional_method(crate::ScriptMethod::Resize, &args, &mut host);
        }
    }

    fn set_context_size(&mut self, width: f32, height: f32) {
        self.inner.set_context_size(width, height);
    }

    fn set_pixel_ratio(&mut self, scale: f32) {
        self.pixel_ratio = scale;
        self.host.borrow().set_pixel_ratio(scale);
    }

    fn set_pointer_modifiers(&mut self, modifiers: u8) {
        self.inner.set_pointer_modifiers(modifiers);
    }

    fn has_advance_handler(&self) -> bool {
        self.inner
            .has_method(crate::ScriptMethod::Advance)
            .unwrap_or(false)
    }

    fn has_draw_handler(&self) -> bool {
        self.inner
            .has_method(crate::ScriptMethod::Draw)
            .unwrap_or(false)
    }

    fn drain_emitted_events(&mut self) -> Vec<(String, nux_engine::ScriptEventPayload)> {
        self.inner
            .drain_emitted_events()
            .into_iter()
            .filter_map(|(name, value)| {
                let payload = match value {
                    crate::ScriptValue::Nil => nux_engine::ScriptEventPayload::None,
                    crate::ScriptValue::Number(n) => {
                        nux_engine::ScriptEventPayload::Number(n)
                    }
                    crate::ScriptValue::Bool(b) => nux_engine::ScriptEventPayload::Bool(b),
                    crate::ScriptValue::String(s) => {
                        nux_engine::ScriptEventPayload::String(s)
                    }
                    _ => return None,
                };
                Some((name, payload))
            })
            .collect()
    }

    fn take_cursor_override(&mut self) -> Option<Option<nux_engine::CursorStyle>> {
        self.inner
            .take_cursor_override()
            .map(|opt| opt.and_then(|kw| nux_engine::CursorStyle::from_css_keyword(&kw)))
    }

    fn drain_haptic_requests(&mut self) -> Vec<nux_engine::ScriptHapticRequest> {
        self.inner
            .drain_haptic_requests()
            .into_iter()
            .map(convert_script_haptic_request)
            .collect()
    }

    fn drain_nested_haptic_events(&mut self) -> Vec<nux_engine::NestedHapticEvent> {
        self.nested_haptics
            .try_borrow_mut()
            .map(|mut sink| sink.drain_events())
            .unwrap_or_default()
    }

    fn take_callback_faulted(&mut self) -> bool {
        let faulted = self.inner.take_callback_faulted();
        if faulted && let Ok(mut sink) = self.nested_haptics.try_borrow_mut() {
            sink.discard_unpublished_plays();
        }
        faulted
    }

    fn has_pointer_handler(&self) -> bool {
        self.inner
            .has_method(crate::ScriptMethod::PointerDown)
            .unwrap_or(false)
            || self
                .inner
                .has_method(crate::ScriptMethod::PointerMove)
                .unwrap_or(false)
            || self
                .inner
                .has_method(crate::ScriptMethod::PointerUp)
                .unwrap_or(false)
            || self
                .inner
                .has_method(crate::ScriptMethod::PointerCancel)
                .unwrap_or(false)
    }

    fn has_wheel_handler(&self) -> bool {
        self.inner
            .has_method(crate::ScriptMethod::PointerScroll)
            .unwrap_or(false)
    }

    fn pointer_event(
        &mut self,
        phase: nux_engine::ScriptPointerPhase,
        pointer_id: i32,
        local_x: f32,
        local_y: f32,
        dx: f32,
        dy: f32,
    ) -> (bool, bool) {
        let method = match phase {
            nux_engine::ScriptPointerPhase::Down => crate::ScriptMethod::PointerDown,
            nux_engine::ScriptPointerPhase::Move => crate::ScriptMethod::PointerMove,
            nux_engine::ScriptPointerPhase::Up => crate::ScriptMethod::PointerUp,
            nux_engine::ScriptPointerPhase::Cancel => crate::ScriptMethod::PointerCancel,
        };
        let _audio_scope = self.enter_audio_mixer_scope();
        let mut host = crate::NoopScriptHost;
        match self
            .inner
            .call_scripted_drawable_pointer(method, pointer_id, local_x, local_y, dx, dy, &mut host)
        {
            Ok(res) => (
                res.invoked,
                res.hit != crate::ScriptedDrawablePointerHit::None,
            ),
            Err(_) => (false, false),
        }
    }

    fn pointer_wheel(&mut self, local_x: f32, local_y: f32, dx: f32, dy: f32) -> (bool, bool) {
        let _audio_scope = self.enter_audio_mixer_scope();
        let mut host = crate::NoopScriptHost;
        let event = nux_kernels::scroll_event::ScrollEvent {
            delta: nux_kernels::math::vec2d::Vec2D::new(dx, dy),
            phase: nux_kernels::scroll_event::ScrollPhase::Update,
            precise: true,
        };
        match self
            .inner
            .call_scripted_drawable_scroll(0, local_x, local_y, event, 0.0, &mut host)
        {
            Ok(res) => (
                res.invoked,
                res.hit != crate::ScriptedDrawablePointerHit::None,
            ),
            Err(_) => (false, false),
        }
    }

    fn draw(&mut self, renderer: &mut dyn nux_render_api::Renderer, factory: &mut dyn Factory) {
        if !self
            .inner
            .has_method(crate::ScriptMethod::Draw)
            .unwrap_or(false)
        {
            return;
        }
        let _audio_scope = self.enter_audio_mixer_scope();
        let _draw_ctx_guard = self
            .host
            .borrow()
            .push_active_draw_context(factory.persistent_context());
        let mut host = crate::NoopScriptHost;
        let _ = self.inner.call_draw(factory, renderer, &mut host);
    }
}

struct EngineScriptVideoController {
    bridge: Rc<RefCell<nux_engine::ScriptVideoBridge>>,
}

impl crate::ScriptVideoController for EngineScriptVideoController {
    fn is_alive(&self) -> bool {
        self.bridge.borrow().alive
    }

    fn duration(&self) -> f64 {
        self.bridge.borrow().duration
    }

    fn position(&self) -> f64 {
        self.bridge.borrow().position
    }

    fn state(&self) -> f64 {
        self.bridge.borrow().state as u8 as f64
    }

    fn caption(&self) -> String {
        self.bridge.borrow().caption.clone()
    }

    fn is_resource_limited(&self) -> bool {
        self.bridge.borrow().is_resource_limited
    }

    fn wants_play(&self) -> bool {
        self.bridge.borrow().wants_play
    }

    fn next_event(&self) -> Option<&'static str> {
        self.bridge
            .borrow_mut()
            .events
            .pop_front()
            .map(|ev| match ev {
                nux_engine::EngineVideoEvent::State(s) => match s {
                    nux_engine::VideoPlaybackState::Opening => "opening",
                    nux_engine::VideoPlaybackState::Ready => "ready",
                    nux_engine::VideoPlaybackState::Playing => "playing",
                    nux_engine::VideoPlaybackState::Paused => "paused",
                    nux_engine::VideoPlaybackState::Seeking => "seeking",
                    nux_engine::VideoPlaybackState::Buffering => "buffering",
                    nux_engine::VideoPlaybackState::Ended => "ended",
                    nux_engine::VideoPlaybackState::Failed => "failed",
                    nux_engine::VideoPlaybackState::Disposed => "disposed",
                },
                nux_engine::EngineVideoEvent::FirstFrame => "firstFrame",
                nux_engine::EngineVideoEvent::Looped => "looped",
                nux_engine::EngineVideoEvent::PlayBlocked => "playBlocked",
                nux_engine::EngineVideoEvent::Error => "error",
                nux_engine::EngineVideoEvent::ResourceLimited(true) => "resourceLimited",
                nux_engine::EngineVideoEvent::ResourceLimited(false) => "resourceRestored",
            })
    }

    fn render_image(&self) -> Option<Rc<dyn nux_render_api::RenderImage>> {
        self.bridge.borrow().frame_image.clone()
    }

    fn play(&self) {
        self.bridge
            .borrow_mut()
            .pending_commands
            .push(nux_engine::ScriptVideoCommand::Play);
    }

    fn pause(&self) {
        self.bridge
            .borrow_mut()
            .pending_commands
            .push(nux_engine::ScriptVideoCommand::Pause);
    }

    fn seek(&self, seconds: f64) {
        self.bridge
            .borrow_mut()
            .pending_commands
            .push(nux_engine::ScriptVideoCommand::Seek(seconds));
    }

    fn set_rate(&self, rate: f32) {
        self.bridge
            .borrow_mut()
            .pending_commands
            .push(nux_engine::ScriptVideoCommand::SetRate(rate));
    }

    fn set_volume(&self, volume: f32) {
        self.bridge
            .borrow_mut()
            .pending_commands
            .push(nux_engine::ScriptVideoCommand::SetVolume(volume));
    }

    fn set_muted(&self, muted: bool) {
        self.bridge
            .borrow_mut()
            .pending_commands
            .push(nux_engine::ScriptVideoCommand::SetMuted(muted));
    }

    fn set_looping(&self, enabled: bool) {
        self.bridge
            .borrow_mut()
            .pending_commands
            .push(nux_engine::ScriptVideoCommand::SetLooping(enabled));
    }

    fn set_loop_range(&self, start: f64, end: f64) {
        self.bridge
            .borrow_mut()
            .pending_commands
            .push(nux_engine::ScriptVideoCommand::SetLoopRange { start, end });
    }
}

struct NestedArtboardInner {
    scope_id: u64,
    scene: RefCell<nux_engine::Scene>,
    sink: Rc<RefCell<NestedArtboardHaptics>>,
}

impl Drop for NestedArtboardInner {
    fn drop(&mut self) {
        if let Ok(mut sink) = self.sink.try_borrow_mut() {
            sink.push_scope_dropped(self.scope_id);
        }
    }
}

struct EngineScriptArtboard {
    template: nux_engine::ScriptArtboardTemplate,
    host: Rc<RefCell<EngineScriptHost>>,
    factory: Rc<RefCell<Box<dyn Factory>>>,
    audio_mixer: Arc<AudioProcessorMixer>,
    audio_shared_budget: Arc<crate::vm::luau_audio_shared::SharedBudget>,
    scene_init: Option<Rc<dyn Fn(&mut nux_engine::Scene)>>,
    inner: Rc<NestedArtboardInner>,
    nested_subscenes: Rc<RefCell<Vec<std::rc::Weak<NestedArtboardInner>>>>,
    frame_origin: bool,
}

impl EngineScriptArtboard {
    #[allow(clippy::too_many_arguments)]
    fn new(
        template: nux_engine::ScriptArtboardTemplate,
        host: Rc<RefCell<EngineScriptHost>>,
        factory: Rc<RefCell<Box<dyn Factory>>>,
        audio_mixer: Arc<AudioProcessorMixer>,
        audio_shared_budget: Arc<crate::vm::luau_audio_shared::SharedBudget>,
        scene_init: Option<Rc<dyn Fn(&mut nux_engine::Scene)>>,
        pixel_ratio: f32,
        sink: Rc<RefCell<NestedArtboardHaptics>>,
        nested_subscenes: Rc<RefCell<Vec<std::rc::Weak<NestedArtboardInner>>>>,
        emit_init_haptics: bool,
    ) -> Self {
        let scope_id = sink.borrow_mut().alloc_scope_id();
        let mut scene = nux_engine::Scene::with_size(template.width, template.height);
        scene.haptics.set_forward_all_stops(true);
        scene.set_pixel_ratio(pixel_ratio);
        let backend = EngineScriptBackend::new_with_audio_resources(
            Rc::clone(&host),
            Rc::clone(&factory),
            Arc::clone(&audio_mixer),
            Arc::clone(&audio_shared_budget),
            false,
        );
        if let Some(installer) = nux_engine::ExternalScriptBackend::audio_processor_installer(&backend)
        {
            scene.scene3d.set_audio_installer(installer);
        }
        scene.scripts.set_external_backend(Box::new(backend));
        if let Some(init) = scene_init.as_ref() {
            init(&mut scene);
            scene.scripts.set_scene_initializer(Rc::clone(init));
        }
        for batch in &template.init_batches {
            let _ = scene.apply_command_buffer(batch);
        }
        let report = scene.step(0.0);
        scene.refresh_layout();
        if emit_init_haptics
            && !report.haptic_commands.is_empty()
            && let Ok(mut sink_guard) = sink.try_borrow_mut()
        {
            for command in report.haptic_commands {
                sink_guard.push_command(scope_id, command);
            }
        }
        let inner = Rc::new(NestedArtboardInner {
            scope_id,
            scene: RefCell::new(scene),
            sink,
        });
        if let Ok(mut list) = nested_subscenes.try_borrow_mut() {
            list.retain(|weak| weak.strong_count() != 0);
            list.push(Rc::downgrade(&inner));
        }
        Self {
            template,
            host,
            factory,
            audio_mixer,
            audio_shared_budget,
            scene_init,
            inner,
            nested_subscenes,
            frame_origin: true,
        }
    }
}

impl crate::ScriptArtboard for EngineScriptArtboard {
    fn retained_handle(&self) -> Box<dyn crate::ScriptArtboard> {
        Box::new(Self {
            template: self.template.clone(),
            host: Rc::clone(&self.host),
            factory: Rc::clone(&self.factory),
            audio_mixer: Arc::clone(&self.audio_mixer),
            audio_shared_budget: Arc::clone(&self.audio_shared_budget),
            scene_init: self.scene_init.clone(),
            inner: Rc::clone(&self.inner),
            nested_subscenes: Rc::clone(&self.nested_subscenes),
            frame_origin: self.frame_origin,
        })
    }

    fn width(&self) -> f32 {
        self.inner.scene.borrow().viewport_size().0
    }

    fn height(&self) -> f32 {
        self.inner.scene.borrow().viewport_size().1
    }

    fn frame_origin(&self) -> bool {
        self.frame_origin
    }

    fn set_width(&mut self, width: f32) {
        let h = self.inner.scene.borrow().viewport_size().1;
        self.inner.scene.borrow_mut().set_viewport_size(width, h);
    }

    fn set_height(&mut self, height: f32) {
        let w = self.inner.scene.borrow().viewport_size().0;
        self.inner.scene.borrow_mut().set_viewport_size(w, height);
    }

    fn set_frame_origin(&mut self, frame_origin: bool) {
        self.frame_origin = frame_origin;
    }

    fn bounds(&self) -> nux_render_api::Aabb {
        let (w, h) = self.inner.scene.borrow().viewport_size();
        nux_render_api::Aabb::new(0.0, 0.0, w, h)
    }

    fn add_to_path(
        &mut self,
        _path: &mut nux_render_api::RawPath,
        _transform: Option<nux_render_api::Mat2D>,
    ) -> std::result::Result<(), ScriptError> {
        Ok(())
    }

    fn dispatch_input(
        &mut self,
        _method: crate::ScriptMethod,
        _invocation: &crate::ScriptListenerInvocation,
    ) -> std::result::Result<u32, ScriptError> {
        Ok(0)
    }

    fn dispatch_scroll(
        &mut self,
        _pointer_id: i32,
        _x: f32,
        _y: f32,
        _event: nux_kernels::scroll_event::ScrollEvent,
        _timestamp_seconds: f32,
    ) -> std::result::Result<u32, ScriptError> {
        Ok(0)
    }

    fn instance(
        &self,
        _view_model: Option<ScriptViewModel>,
    ) -> std::result::Result<Box<dyn crate::ScriptArtboard>, ScriptError> {
        let dpr = self.host.borrow().pixel_ratio();
        Ok(Box::new(Self::new(
            self.template.clone(),
            Rc::clone(&self.host),
            Rc::clone(&self.factory),
            Arc::clone(&self.audio_mixer),
            Arc::clone(&self.audio_shared_budget),
            self.scene_init.clone(),
            dpr,
            Rc::clone(&self.inner.sink),
            Rc::clone(&self.nested_subscenes),
            true,
        )))
    }

    fn advance(&mut self, seconds: f32) -> std::result::Result<bool, ScriptError> {
        let dpr = self.host.borrow().pixel_ratio();
        let report = {
            let mut scene = self.inner.scene.borrow_mut();
            scene.set_pixel_ratio(dpr);
            scene.step(seconds)
        };
        if !report.haptic_commands.is_empty()
            && let Ok(mut sink) = self.inner.sink.try_borrow_mut()
        {
            for command in report.haptic_commands {
                sink.push_command(self.inner.scope_id, command);
            }
        }
        Ok(report.owes_time)
    }

    fn draw(
        &mut self,
        factory: &mut dyn Factory,
        renderer: &mut dyn nux_render_api::Renderer,
    ) -> std::result::Result<(), ScriptError> {
        let _draw_ctx_guard = self
            .host
            .borrow()
            .push_active_draw_context(factory.persistent_context());
        self.inner.scene.borrow_mut().draw(renderer, factory);
        Ok(())
    }
}

#[cfg(all(test, feature = "compiler"))]
mod audio_budget_teardown_tests {
    use super::*;
    use nux_engine::ExternalScriptBackend;
    use nux_render_api::{PersistentFactory, RecordingFactory};

    #[test]
    fn root_backend_drop_closes_shared_budget_and_breaks_scene3d_self_hold_cycles() {
        let recording = PersistentFactory::new(RecordingFactory::new());
        let ctx = recording.persistent_context().expect("persistent context");
        let factory_cell: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(ctx)));
        let host = Rc::new(RefCell::new(EngineScriptHost::new()));

        let backend = EngineScriptBackend::new(Rc::clone(&host), Rc::clone(&factory_cell));
        let budget = Arc::clone(&backend.audio_shared_budget);
        let mixer = backend.audio_mixer();

        // A borrowed nested sub-scene backend MUST NOT close the shared budget when dropped.
        let nested_backend = EngineScriptBackend::new_with_audio_resources(
            Rc::clone(&host),
            Rc::clone(&factory_cell),
            Arc::clone(&mixer),
            Arc::clone(&budget),
            false,
        );
        drop(nested_backend);
        assert!(
            !budget.is_closed(),
            "dropping a nested sub-scene backend must not close the player's shared budget"
        );

        let installer = backend
            .audio_processor_installer()
            .expect("audio processor installer");

        // Scene3D VM #1 creates a Ring self-hold cycle (`r:send(r)`) and a Snapshot
        // mutual-hold cycle (`s1 <-> s2`), then unmounts.
        let mut vm1 = nux_luau_vm::Vm::new().expect("vm1");
        let mut scope1 = installer
            .install_on_scene3d_vm(&mut vm1)
            .expect("install on vm1");
        let cycle_bc = crate::luau::compile_raw(
            br#"
            local r = Audio.Ring.create(1024)
            assert(r:send(r))
            local s1 = Audio.Snapshot.create(1024)
            local s2 = Audio.Snapshot.create(1024)
            assert(s1:publish(s2))
            assert(s2:publish(s1))
            "#,
        );
        vm1.load(b"cycle", &cycle_bc)
            .expect("load cycle")
            .call::<_, ()>(&mut vm1, ())
            .expect("exec cycle");

        // Scene3D VM #2 shares the same budget and stays alive while VM #1 unmounts.
        let mut vm2 = nux_luau_vm::Vm::new().expect("vm2");
        let mut scope2 = installer
            .install_on_scene3d_vm(&mut vm2)
            .expect("install on vm2");

        scope1.dispose();
        drop(scope1);
        drop(vm1);

        // Self-hold cycles in VM #1 are still alive until player teardown, AND sibling VM #2's
        // shared budget remains open and usable.
        assert!(!budget.is_closed());
        assert!(
            budget.used_bytes() > 0 && budget.live_objects() > 0,
            "self-hold cycles keep shared budget bytes live until player teardown"
        );
        let sibling_bc = crate::luau::compile_raw(
            br#"
            local ok_ring = Audio.Ring.create(512)
            assert(ok_ring:send({ alive = true }))
            "#,
        );
        vm2.load(b"sibling", &sibling_bc)
            .expect("load sibling")
            .call::<_, ()>(&mut vm2, ())
            .expect("sibling must continue allocating from open shared budget");

        // Tear down VM #2 and drop the root player backend -> shared budget closes,
        // breaking every Ring/Snapshot self-hold cycle and releasing all bytes & objects!
        scope2.dispose();
        drop(scope2);
        drop(vm2);
        drop(installer);
        drop(backend);

        assert!(
            budget.is_closed(),
            "root EngineScriptBackend drop must close the player's shared audio budget"
        );
        assert_eq!(
            budget.used_bytes(),
            0,
            "closing the shared budget on player teardown must break self-hold cycles and release all bytes"
        );
        assert_eq!(
            budget.live_objects(),
            0,
            "closing the shared budget on player teardown must release all cyclic shared objects"
        );
    }
}
