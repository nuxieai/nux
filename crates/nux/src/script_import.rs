//! Authenticated, factory-first host setup around the translated File importer.
//! Script programs and object lifecycle belong to the native File, not this seam.
use nux_binary::{Context, Error, Result, ensure};
use nux_render_api::{Factory, GpuCanvasShaderProvenance};
use nux_runtime::{ScriptError, ScriptInstance, ScriptViewModel};
use nux_scripting::host_commands::{HostCommand, HostCommandLimits};
use nux_scripting::vm::{ScriptExecutionLimits, ScriptVm};
use std::{
    any::Any,
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    rc::Rc,
    sync::Arc,
};

/// Explicit configuration for an exact-artifact import that exposes one
/// caller-named, product-neutral script module.
#[cfg(feature = "scripting")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostCommandImportConfig {
    module_name: String,
    execution_limits: ScriptExecutionLimits,
    command_limits: HostCommandLimits,
}

#[cfg(feature = "scripting")]
impl HostCommandImportConfig {
    /// Build only the caller-named host module. Import still requires a
    /// separately minted exact-artifact capability and its execution limits.
    pub fn extension(&self) -> Arc<dyn ScriptHostExtension> {
        Arc::new(GenericHostCommandExtension {
            module_name: self.module_name.clone(),
            limits: self.command_limits,
        })
    }
    pub fn new(
        module_name: impl Into<String>,
        execution_limits: ScriptExecutionLimits,
        command_limits: HostCommandLimits,
    ) -> Result<Self> {
        let module_name = module_name.into();
        ensure!(
            !module_name.is_empty()
                && module_name.len() <= nux_scripting::host_commands::MAX_HOST_MODULE_NAME_BYTES,
            "host module name must contain 1 to {} UTF-8 bytes",
            nux_scripting::host_commands::MAX_HOST_MODULE_NAME_BYTES
        );
        execution_limits
            .validate()
            .context("invalid trusted script execution limits")?;
        command_limits
            .validate()
            .map_err(|error| Error::msg(error.to_string()))
            .context("invalid host command limits")?;
        Ok(Self {
            module_name,
            execution_limits,
            command_limits,
        })
    }

    pub fn module_name(&self) -> &str {
        &self.module_name
    }

    pub const fn execution_limits(&self) -> ScriptExecutionLimits {
        self.execution_limits
    }

    pub const fn command_limits(&self) -> HostCommandLimits {
        self.command_limits
    }
}

#[cfg(feature = "scripting")]
#[derive(Debug)]
struct GenericHostCommandExtension {
    module_name: String,
    limits: HostCommandLimits,
}

#[cfg(feature = "scripting")]
impl ScriptHostExtension for GenericHostCommandExtension {
    fn install(
        &self,
        vm: &ScriptVm,
    ) -> std::result::Result<Box<dyn ScriptHostExtensionInstance>, nux_runtime::ScriptError> {
        nux_scripting::host_commands::HostCommandHost::install(vm, &self.module_name, self.limits)
            .map(|host| Box::new(host) as Box<dyn ScriptHostExtensionInstance>)
            .map_err(|error| nux_runtime::ScriptError::new(error.to_string()))
    }
}

#[cfg(feature = "scripting")]
impl ScriptHostExtensionInstance for nux_scripting::host_commands::HostCommandHost {
    fn effects_type_id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<Vec<HostCommand>>()
    }

    fn begin_cycle(&self) -> Box<dyn Any> {
        Box::new(self.begin_cycle())
    }

    fn rollback_cycle(
        &self,
        checkpoint: Box<dyn Any>,
    ) -> std::result::Result<(), nux_runtime::ScriptError> {
        let checkpoint = checkpoint
            .downcast::<nux_scripting::host_commands::HostCycleCheckpoint>()
            .map_err(|_| nux_runtime::ScriptError::new("host command checkpoint mismatch"))?;
        self.rollback_cycle(*checkpoint);
        Ok(())
    }

    fn checkpoint_effects(&self) -> Box<dyn Any> {
        Box::new(self.checkpoint_effects())
    }

    fn rollback_effects(
        &self,
        checkpoint: Box<dyn Any>,
    ) -> std::result::Result<(), nux_runtime::ScriptError> {
        let checkpoint = checkpoint
            .downcast::<nux_scripting::host_commands::HostEffectCheckpoint>()
            .map_err(|_| nux_runtime::ScriptError::new("host command checkpoint mismatch"))?;
        self.rollback_effects(*checkpoint);
        Ok(())
    }

    fn drain_effects(&self) -> ScriptHostEffects {
        ScriptHostEffects::new(self.drain_effects())
    }

    fn commit_error(&self) -> Option<nux_runtime::ScriptError> {
        self.callback_failure().map(nux_runtime::ScriptError::new)
    }
}

/// Baseline-owned injection point for product-specific VM modules and effects.
#[cfg(feature = "scripting")]
pub trait ScriptHostExtension: std::fmt::Debug {
    fn install(
        &self,
        vm: &ScriptVm,
    ) -> std::result::Result<Box<dyn ScriptHostExtensionInstance>, nux_runtime::ScriptError>;
}

/// Dynamically typed host-effect payload with a type witness derived from the
/// payload itself. Construction is generic so implementations cannot pair an
/// arbitrary type id with a different boxed value.
#[cfg(feature = "scripting")]
pub struct ScriptHostEffects {
    value: Box<dyn Any>,
    type_id: std::any::TypeId,
}

#[cfg(feature = "scripting")]
impl ScriptHostEffects {
    pub fn new<T: 'static>(value: T) -> Self {
        Self {
            value: Box::new(value),
            type_id: std::any::TypeId::of::<T>(),
        }
    }

    pub fn type_id(&self) -> std::any::TypeId {
        self.type_id
    }

    pub fn downcast<T: 'static>(self) -> Result<T, Self> {
        match self.value.downcast::<T>() {
            Ok(value) => Ok(*value),
            Err(value) => Err(Self {
                value,
                type_id: self.type_id,
            }),
        }
    }
}

#[cfg(feature = "scripting")]
impl std::fmt::Debug for ScriptHostEffects {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ScriptHostEffects")
            .field("type_id", &self.type_id)
            .finish_non_exhaustive()
    }
}

/// One installed host extension associated with a single script VM.
#[cfg(feature = "scripting")]
pub trait ScriptHostExtensionInstance: std::fmt::Debug {
    /// Concrete type returned by [`Self::drain_effects`]. Transactions inspect
    /// this before draining so a mismatched projector cannot consume effects.
    fn effects_type_id(&self) -> std::any::TypeId;
    fn begin_cycle(&self) -> Box<dyn Any>;
    fn rollback_cycle(
        &self,
        checkpoint: Box<dyn Any>,
    ) -> std::result::Result<(), nux_runtime::ScriptError>;
    fn checkpoint_effects(&self) -> Box<dyn Any>;
    fn rollback_effects(
        &self,
        checkpoint: Box<dyn Any>,
    ) -> std::result::Result<(), nux_runtime::ScriptError>;
    fn drain_effects(&self) -> ScriptHostEffects;

    /// A transaction-level failure side channel for protected callback
    /// errors that the pinned runtime intentionally consumes internally.
    fn commit_error(&self) -> Option<nux_runtime::ScriptError> {
        None
    }
}

/// Script host with no injected modules and an empty effect stream.
///
/// Product program adapters use this when an authenticated artifact needs the
/// translated scripting lifecycle but the embedding did not request the
/// optional portable host-command module.
#[cfg(feature = "scripting")]
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopScriptHostExtension;

#[cfg(feature = "scripting")]
#[derive(Debug)]
struct NoopScriptHostExtensionInstance;

#[cfg(feature = "scripting")]
impl ScriptHostExtension for NoopScriptHostExtension {
    fn install(
        &self,
        _vm: &ScriptVm,
    ) -> std::result::Result<Box<dyn ScriptHostExtensionInstance>, nux_runtime::ScriptError> {
        Ok(Box::new(NoopScriptHostExtensionInstance))
    }
}

#[cfg(feature = "scripting")]
impl ScriptHostExtensionInstance for NoopScriptHostExtensionInstance {
    fn effects_type_id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<()>()
    }

    fn begin_cycle(&self) -> Box<dyn Any> {
        Box::new(())
    }

    fn rollback_cycle(
        &self,
        _checkpoint: Box<dyn Any>,
    ) -> std::result::Result<(), nux_runtime::ScriptError> {
        Ok(())
    }

    fn checkpoint_effects(&self) -> Box<dyn Any> {
        Box::new(())
    }

    fn rollback_effects(
        &self,
        _checkpoint: Box<dyn Any>,
    ) -> std::result::Result<(), nux_runtime::ScriptError> {
        Ok(())
    }

    fn drain_effects(&self) -> ScriptHostEffects {
        ScriptHostEffects::new(())
    }
}

#[cfg(feature = "scripting")]
#[derive(Debug, Clone, PartialEq, Eq)]
enum ScriptExecutionBinding {
    ExactArtifact {
        artifact_size: u64,
        artifact_sha256: [u8; 32],
    },
}

/// Opaque authority to execute imported scripts with an injected host.
///
/// Safe baseline APIs can consume but cannot mint this value. Product policy
/// must authenticate exact bytes before using an unsafe constructor.
#[cfg(feature = "scripting")]
#[derive(Clone)]
pub struct ScriptExecutionCapability {
    binding: ScriptExecutionBinding,
    extension: Arc<dyn ScriptHostExtension>,
    native_shader_code: bool,
    program_adapter: Option<Arc<dyn nux_runtime::ScriptProgramAdapter>>,
}

#[cfg(feature = "scripting")]
impl std::fmt::Debug for ScriptExecutionCapability {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ScriptExecutionCapability")
            .field("binding", &self.binding)
            .field("extension", &self.extension)
            .finish()
    }
}

#[cfg(feature = "scripting")]
impl ScriptExecutionCapability {
    /// Mint authority for exact bytes after an upper layer verifies them.
    ///
    /// # Safety
    ///
    /// The caller must have authenticated `artifact_bytes` according to its
    /// product trust policy and must provide only the intended host extension.
    #[doc(hidden)]
    pub unsafe fn for_verified_artifact_unchecked(
        artifact_bytes: &[u8],
        extension: Arc<dyn ScriptHostExtension>,
    ) -> Result<Self> {
        use sha2::{Digest as _, Sha256};

        Ok(Self {
            binding: ScriptExecutionBinding::ExactArtifact {
                artifact_size: u64::try_from(artifact_bytes.len())
                    .context("script artifact length does not fit in u64")?,
                artifact_sha256: Sha256::digest(artifact_bytes).into(),
            },
            extension,
            native_shader_code: false,
            program_adapter: None,
        })
    }

    /// Mint script and native-shader authority for exact trusted-exporter bytes.
    ///
    /// # Safety
    ///
    /// In addition to authenticating `artifact_bytes`, the caller must have
    /// established that every native shader payload was produced by the
    /// product's trusted MSL compiler/exporter and is valid for unsafe Metal
    /// passthrough. A signature or digest alone does not establish this.
    #[doc(hidden)]
    pub unsafe fn for_verified_native_shader_artifact_unchecked(
        artifact_bytes: &[u8],
        extension: Arc<dyn ScriptHostExtension>,
    ) -> Result<Self> {
        use sha2::{Digest as _, Sha256};

        Ok(Self {
            binding: ScriptExecutionBinding::ExactArtifact {
                artifact_size: u64::try_from(artifact_bytes.len())
                    .context("script artifact length does not fit in u64")?,
                artifact_sha256: Sha256::digest(artifact_bytes).into(),
            },
            extension,
            native_shader_code: true,
            program_adapter: None,
        })
    }

    /// Attach a product-owned program family after the enclosing artifact has
    /// already been authenticated. Unclaimed assets still use the ordinary
    /// Luau backend.
    #[doc(hidden)]
    pub fn with_program_adapter(
        mut self,
        adapter: Arc<dyn nux_runtime::ScriptProgramAdapter>,
    ) -> Self {
        self.program_adapter = Some(adapter);
        self
    }

    fn authorizes(&self, artifact_bytes: &[u8]) -> bool {
        use sha2::{Digest as _, Sha256};

        let ScriptExecutionBinding::ExactArtifact {
            artifact_size,
            artifact_sha256,
        } = self.binding;
        u64::try_from(artifact_bytes.len()) == Ok(artifact_size)
            && <[u8; 32]>::from(Sha256::digest(artifact_bytes)) == artifact_sha256
    }

    /// Native code requires the stronger, compiler-provenance-bearing exact
    /// artifact constructor. Generic script authority is intentionally inert.
    fn authorizes_native_shader_code(&self) -> bool {
        self.native_shader_code
    }
}

#[cfg(all(
    feature = "scripting",
    any(feature = "ore-metal-authored-msl", feature = "android-authored-wgsl")
))]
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

#[cfg(all(
    feature = "scripting",
    not(any(feature = "ore-metal-authored-msl", feature = "android-authored-wgsl"))
))]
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
    bound_render_context: Option<nux_render_api::PersistentFactoryContext>,
    /// Stack of `factory.persistent_context()` snapshots captured from the active
    /// `&mut dyn Factory` passed into `draw(...)` so nested draw-time component
    /// instantiation verifies against the live draw factory without re-borrowing
    /// the outer `Rc<RefCell<Box<dyn Factory>>>`.
    active_draw_contexts: Rc<RefCell<Vec<Option<nux_render_api::PersistentFactoryContext>>>>,
    pixel_ratio: std::cell::Cell<f32>,
    image_decoder: RefCell<Option<Arc<dyn nux_scripting::ScriptImageDecoder>>>,
    shaders: StringSlotMap<(Vec<u8>, Option<GpuCanvasShaderProvenance>)>,
    programs: StringSlotMap<nux_scripting::vm::ScriptProgram>,
    pending_scripts: StringSlotMap<Vec<u8>>,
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
        Self {
            vm: None,
            bound_render_context: None,
            active_draw_contexts: Rc::new(RefCell::new(Vec::new())),
            pixel_ratio: std::cell::Cell::new(1.0),
            image_decoder: RefCell::new(None),
            shaders: StringSlotMap::new(),
            programs: StringSlotMap::new(),
            pending_scripts: StringSlotMap::new(),
        }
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

    /// Install or clear a host-provided [`nux_scripting::ScriptImageDecoder`]
    /// backing Luau `context:decodeImage(buf)` on this host's script VM.
    ///
    /// Passing `None` restores the default built-in decoder
    /// (`nux_image_codec::decode_image_rgba`). May be called before or after
    /// the script VM is lazily initialized.
    pub fn set_image_decoder(&self, decoder: Option<Arc<dyn nux_scripting::ScriptImageDecoder>>) {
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
            .is_some_and(|vm| nux_runtime::ScriptingVm::has_pending_async_work(vm.as_ref()))
    }

    /// Drives the global async work pool (up to 32 callbacks) and settles any
    /// completed promises (such as `context:decodeImage`) on this host's script
    /// VM. Returns `true` if any promise settled.
    pub fn poll_async_work(&self) -> std::result::Result<bool, ScriptError> {
        let Some(vm) = self.vm.as_ref() else {
            return Ok(false);
        };
        let _ = nux_runtime::rive_poll_async_work(32);
        nux_runtime::ScriptingVm::poll_async_work(vm.as_ref())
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
        let vm = ScriptVm::new_with_execution_limits(ScriptExecutionLimits::new())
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
        self.bound_render_context = Some(candidate);
        self.vm = Some(Rc::new(vm));
        Ok(())
    }

    fn compile_pending_script(
        &mut self,
        name: &str,
        factory: &mut dyn Factory,
    ) -> std::result::Result<nux_scripting::vm::ScriptProgram, ScriptError> {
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
            self.pending_scripts.insert(name.to_owned(), bytes.to_vec());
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
                return Ok(());
            }
        }

        // 3. Non-trivial module scope (or fallback after Scene3D validation failed):
        //    register in `<canvas>` `ScriptVm`, falling back to Scene3D module
        //    validation only for Scene3D handler tables (which return a table
        //    without `draw` rather than a `<canvas>` factory function).
        self.ensure_vm(factory)?;
        let vm = self
            .vm
            .as_ref()
            .ok_or_else(|| ScriptError::new("script VM unavailable"))?;
        match vm.register_protocol_script_with_factory(name, bytes, factory) {
            Ok(program) => {
                self.bound_render_context = Some(candidate_context);
                self.pending_scripts.remove(name);
                self.programs.insert(name.to_owned(), program);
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
                    Ok(())
                } else {
                    Err(err)
                }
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
        Self { host, factory }
    }
}

impl nux_engine::ExternalScriptBackend for EngineScriptBackend {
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
        _protocol: nux_engine::ScriptProtocol,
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
        let mut script_host = nux_runtime::NoopScriptHost;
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
                .map_err(|e| nux_engine::ScriptError::Runtime(e.to_string()))?,
            ActiveFactoryContext::UnborrowedNonPersistent => {
                let mut factory = self.factory.borrow_mut();
                vm.instantiate_registered_script_with_factory_and_size(
                    &program,
                    &mut script_host,
                    factory.as_mut(),
                    width,
                    height,
                )
                .map_err(|e| nux_engine::ScriptError::Runtime(e.to_string()))?
            }
        };
        Ok(Box::new(EngineScriptInstanceAdapter {
            inner,
            host: Rc::clone(&self.host),
            factory: Rc::clone(&self.factory),
            pixel_ratio,
            nested_haptics: Rc::new(RefCell::new(NestedArtboardHaptics::new())),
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
    host: Rc<RefCell<EngineScriptHost>>,
    factory: Rc<RefCell<Box<dyn Factory>>>,
    pixel_ratio: f32,
    nested_haptics: Rc<RefCell<NestedArtboardHaptics>>,
}

fn convert_script_haptic_request(
    req: nux_runtime::ScriptHapticRequest,
) -> nux_engine::ScriptHapticRequest {
    match req {
        nux_runtime::ScriptHapticRequest::Preset { preset, intensity } => {
            nux_engine::ScriptHapticRequest::Preset { preset, intensity }
        }
        nux_runtime::ScriptHapticRequest::Pulses(pulses) => {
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
        nux_runtime::ScriptHapticRequest::Stop => nux_engine::ScriptHapticRequest::Stop,
    }
}

impl nux_engine::ExternalScriptInstance for EngineScriptInstanceAdapter {
    fn set_number(&mut self, name: &str, value: f64) {
        let _ = self
            .inner
            .set_input(name, nux_runtime::ScriptValue::Number(value));
    }

    fn set_bool(&mut self, name: &str, value: bool) {
        let _ = self
            .inner
            .set_input(name, nux_runtime::ScriptValue::Bool(value));
    }

    fn set_string(&mut self, name: &str, value: &str) {
        let _ = self
            .inner
            .set_input(name, nux_runtime::ScriptValue::String(value.to_owned()));
    }

    fn set_color(&mut self, name: &str, value: nux_render_api::ColorInt) {
        let _ = self
            .inner
            .set_input(name, nux_runtime::ScriptValue::Color(value));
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
                    init,
                    self.pixel_ratio,
                    Rc::clone(&self.nested_haptics),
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
                as Rc<dyn nux_runtime::ScriptVideoController>
        });
        let _ = self.inner.set_video_controller(name, controller);
    }

    fn call_trigger(&mut self, name: &str) {
        let mut host = nux_runtime::NoopScriptHost;
        let _ = self.inner.call_input_trigger(name, &mut host);
    }

    fn init(&mut self) -> std::result::Result<bool, nux_engine::ScriptError> {
        if !self
            .inner
            .has_method(nux_runtime::ScriptMethod::Init)
            .unwrap_or(false)
        {
            return Ok(true);
        }
        let mut host = nux_runtime::NoopScriptHost;
        // Release `self.factory` before invoking `init(self, context)` so scripts
        // calling `self.card:instance()` on a nested `Input<Component>` canvas do not
        // re-borrow `self.factory`.
        match resolve_active_factory_context(&self.host, &self.factory)? {
            ActiveFactoryContext::Persistent(mut ctx) => self
                .inner
                .call_init_with_factory(&mut host, &mut ctx)
                .map_err(|e| nux_engine::ScriptError::Runtime(e.to_string())),
            ActiveFactoryContext::UnborrowedNonPersistent => {
                let mut factory = self.factory.borrow_mut();
                self.inner
                    .call_init_with_factory(&mut host, factory.as_mut())
                    .map_err(|e| nux_engine::ScriptError::Runtime(e.to_string()))
            }
        }
    }

    fn advance(&mut self, dt: f32) -> std::result::Result<bool, nux_engine::ScriptError> {
        if !self
            .inner
            .has_method(nux_runtime::ScriptMethod::Advance)
            .unwrap_or(false)
        {
            return Ok(false);
        }
        let mut host = nux_runtime::NoopScriptHost;
        self.inner
            .call_advance_truthy(dt, &mut host)
            .map_err(|e| nux_engine::ScriptError::Runtime(e.to_string()))
    }

    fn measure(
        &mut self,
        max_w: f32,
        max_h: f32,
    ) -> std::result::Result<(f32, f32), nux_engine::ScriptError> {
        let mut host = nux_runtime::NoopScriptHost;
        let args = [
            nux_runtime::ScriptValue::Number(f64::from(max_w)),
            nux_runtime::ScriptValue::Number(f64::from(max_h)),
        ];
        match self
            .inner
            .call_optional_method(nux_runtime::ScriptMethod::Measure, &args, &mut host)
        {
            Ok(nux_runtime::ScriptOptionalMethodResult::Returned(
                nux_runtime::ScriptValue::Vec2 { x: w, y: h },
            )) => Ok((w.max(0.0), h.max(0.0))),
            Ok(_) => Ok((0.0, 0.0)),
            Err(e) => Err(nux_engine::ScriptError::Runtime(e.to_string())),
        }
    }

    fn resize(&mut self, width: f32, height: f32) {
        self.inner.set_context_size(width, height);
        let mut host = nux_runtime::NoopScriptHost;
        let args = [nux_runtime::ScriptValue::Vec2 {
            x: width,
            y: height,
        }];
        let _ =
            self.inner
                .call_optional_method(nux_runtime::ScriptMethod::Resize, &args, &mut host);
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
            .has_method(nux_runtime::ScriptMethod::Advance)
            .unwrap_or(false)
    }

    fn drain_emitted_events(&mut self) -> Vec<(String, nux_engine::ScriptEventPayload)> {
        self.inner
            .drain_emitted_events()
            .into_iter()
            .filter_map(|(name, value)| {
                let payload = match value {
                    nux_runtime::ScriptValue::Nil => nux_engine::ScriptEventPayload::None,
                    nux_runtime::ScriptValue::Number(n) => {
                        nux_engine::ScriptEventPayload::Number(n)
                    }
                    nux_runtime::ScriptValue::Bool(b) => nux_engine::ScriptEventPayload::Bool(b),
                    nux_runtime::ScriptValue::String(s) => {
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
            .has_method(nux_runtime::ScriptMethod::PointerDown)
            .unwrap_or(false)
            || self
                .inner
                .has_method(nux_runtime::ScriptMethod::PointerMove)
                .unwrap_or(false)
            || self
                .inner
                .has_method(nux_runtime::ScriptMethod::PointerUp)
                .unwrap_or(false)
            || self
                .inner
                .has_method(nux_runtime::ScriptMethod::PointerCancel)
                .unwrap_or(false)
    }

    fn has_wheel_handler(&self) -> bool {
        self.inner
            .has_method(nux_runtime::ScriptMethod::PointerScroll)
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
            nux_engine::ScriptPointerPhase::Down => nux_runtime::ScriptMethod::PointerDown,
            nux_engine::ScriptPointerPhase::Move => nux_runtime::ScriptMethod::PointerMove,
            nux_engine::ScriptPointerPhase::Up => nux_runtime::ScriptMethod::PointerUp,
            nux_engine::ScriptPointerPhase::Cancel => nux_runtime::ScriptMethod::PointerCancel,
        };
        let mut host = nux_runtime::NoopScriptHost;
        match self
            .inner
            .call_scripted_drawable_pointer(method, pointer_id, local_x, local_y, dx, dy, &mut host)
        {
            Ok(res) => (
                res.invoked,
                res.hit != nux_runtime::ScriptedDrawablePointerHit::None,
            ),
            Err(_) => (false, false),
        }
    }

    fn pointer_wheel(&mut self, local_x: f32, local_y: f32, dx: f32, dy: f32) -> (bool, bool) {
        let mut host = nux_runtime::NoopScriptHost;
        let event = nux_runtime::source::scroll_event::ScrollEvent {
            delta: nux_runtime::source::math::vec2d::Vec2D::new(dx, dy),
            phase: nux_runtime::source::scroll_event::ScrollPhase::Update,
            precise: true,
        };
        match self
            .inner
            .call_scripted_drawable_scroll(0, local_x, local_y, event, 0.0, &mut host)
        {
            Ok(res) => (
                res.invoked,
                res.hit != nux_runtime::ScriptedDrawablePointerHit::None,
            ),
            Err(_) => (false, false),
        }
    }

    fn draw(&mut self, renderer: &mut dyn nux_render_api::Renderer, factory: &mut dyn Factory) {
        if !self
            .inner
            .has_method(nux_runtime::ScriptMethod::Draw)
            .unwrap_or(false)
        {
            return;
        }
        let _draw_ctx_guard = self
            .host
            .borrow()
            .push_active_draw_context(factory.persistent_context());
        let mut host = nux_runtime::NoopScriptHost;
        let _ = self.inner.call_draw(factory, renderer, &mut host);
    }
}

struct EngineScriptVideoController {
    bridge: Rc<RefCell<nux_engine::ScriptVideoBridge>>,
}

impl nux_runtime::ScriptVideoController for EngineScriptVideoController {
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
    scene_init: Option<Rc<dyn Fn(&mut nux_engine::Scene)>>,
    inner: Rc<NestedArtboardInner>,
    frame_origin: bool,
}

impl EngineScriptArtboard {
    fn new(
        template: nux_engine::ScriptArtboardTemplate,
        host: Rc<RefCell<EngineScriptHost>>,
        factory: Rc<RefCell<Box<dyn Factory>>>,
        scene_init: Option<Rc<dyn Fn(&mut nux_engine::Scene)>>,
        pixel_ratio: f32,
        sink: Rc<RefCell<NestedArtboardHaptics>>,
        emit_init_haptics: bool,
    ) -> Self {
        let scope_id = sink.borrow_mut().alloc_scope_id();
        let mut scene = nux_engine::Scene::with_size(template.width, template.height);
        scene.haptics.set_forward_all_stops(true);
        scene.set_pixel_ratio(pixel_ratio);
        scene
            .scripts
            .set_external_backend(Box::new(EngineScriptBackend::new(
                Rc::clone(&host),
                Rc::clone(&factory),
            )));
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
        Self {
            template,
            host,
            factory,
            scene_init,
            inner: Rc::new(NestedArtboardInner {
                scope_id,
                scene: RefCell::new(scene),
                sink,
            }),
            frame_origin: true,
        }
    }
}

impl nux_runtime::ScriptArtboard for EngineScriptArtboard {
    fn retained_handle(&self) -> Box<dyn nux_runtime::ScriptArtboard> {
        Box::new(Self {
            template: self.template.clone(),
            host: Rc::clone(&self.host),
            factory: Rc::clone(&self.factory),
            scene_init: self.scene_init.clone(),
            inner: Rc::clone(&self.inner),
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
        _method: nux_runtime::ScriptMethod,
        _invocation: &nux_runtime::ScriptListenerInvocation,
    ) -> std::result::Result<u32, ScriptError> {
        Ok(0)
    }

    fn dispatch_scroll(
        &mut self,
        _pointer_id: i32,
        _x: f32,
        _y: f32,
        _event: nux_runtime::source::scroll_event::ScrollEvent,
        _timestamp_seconds: f32,
    ) -> std::result::Result<u32, ScriptError> {
        Ok(0)
    }

    fn instance(
        &self,
        _view_model: Option<ScriptViewModel>,
    ) -> std::result::Result<Box<dyn nux_runtime::ScriptArtboard>, ScriptError> {
        let dpr = self.host.borrow().pixel_ratio();
        Ok(Box::new(Self::new(
            self.template.clone(),
            Rc::clone(&self.host),
            Rc::clone(&self.factory),
            self.scene_init.clone(),
            dpr,
            Rc::clone(&self.inner.sink),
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

#[cfg(test)]
mod registration_tests {
    use super::*;

    #[derive(Debug)]
    struct Adapter {
        handled: Vec<String>,
    }

    impl nux_runtime::ScriptProgramAdapter for Adapter {
        fn register_script_asset(
            &self,
            registration: &ScriptAssetRegistration<'_>,
        ) -> Option<ScriptAssetRegistrationResult> {
            self.handled
                .iter()
                .any(|name| name == registration.name)
                .then(|| ScriptAssetRegistrationResult {
                    completed: true,
                    missing_dependencies: vec![format!("adapter:{}", registration.name)],
                    ..Default::default()
                })
        }

        fn instantiate_program(
            &self,
            _program: &RuntimeScriptProgram,
            _context_present: bool,
            _context_source: Option<ScriptedContextSource>,
            _view_model: Option<ScriptViewModel>,
            _parent_view_models: Vec<Option<ScriptViewModel>>,
            _host: &mut dyn ScriptHost,
        ) -> Option<std::result::Result<Box<dyn ScriptInstance>, ScriptError>> {
            None
        }
    }

    fn summary(result: ScriptAssetRegistrationResult) -> (bool, bool, Vec<String>, Option<String>) {
        (
            result.completed,
            result.program.is_some(),
            result.missing_dependencies,
            result.error.map(|error| error.to_string()),
        )
    }

    #[test]
    fn adapter_registration_preserves_order_for_all_none_and_mixed_routes() {
        let scripts = ["left", "middle", "right"].map(|name| ScriptAssetRegistration {
            name,
            bytecode: &[255],
            is_protocol: false,
            missing_dependencies: Vec::new(),
        });
        // Invalid VM bytecode has a distinct observable result from adapter-owned
        // payloads. Use the real VM as the oracle for assets delegated unchanged.
        let baseline = ScriptVm::new()
            .register_script_assets(&scripts)
            .into_iter()
            .map(summary)
            .collect::<Vec<_>>();
        assert_eq!(baseline.len(), scripts.len());
        assert!(
            baseline
                .iter()
                .all(|result| !result.0 && result.3.is_some())
        );
        let cases: [Option<&[&str]>; 5] = [
            None,
            Some(&[]),
            Some(&["left", "middle", "right"]),
            Some(&["middle"]),
            Some(&["left", "right"]),
        ];
        for handled in cases {
            let installed = InstalledScripts {
                host: Box::new(NoopScriptHostExtensionInstance),
                shader_authorities: RefCell::new(HashMap::new()),
                vm: Rc::new(ScriptVm::new()),
                program_adapter: handled.map(|names| {
                    Arc::new(Adapter {
                        handled: names.iter().map(|name| (*name).to_owned()).collect(),
                    }) as Arc<dyn nux_runtime::ScriptProgramAdapter>
                }),
            };
            let expected = scripts
                .iter()
                .zip(&baseline)
                .map(|(script, delegated)| {
                    if handled.is_some_and(|names| names.contains(&script.name)) {
                        (true, false, vec![format!("adapter:{}", script.name)], None)
                    } else {
                        delegated.clone()
                    }
                })
                .collect::<Vec<_>>();
            let actual = installed
                .register_script_assets(&scripts)
                .into_iter()
                .map(summary)
                .collect::<Vec<_>>();
            assert_eq!(actual, expected, "adapter routes: {handled:?}");
            assert!(installed.register_script_assets(&[]).is_empty());
        }
    }

    #[test]
    fn attach_to_empty_surface_registers_script_and_shader_and_rolls_back_bad_bytecode() {
        use nux_render_api::{PersistentFactory, RecordingFactory};
        use nux_runtime::page_player::{
            Command, CommandValue, DriverFault, DriverRound, HostDriver, ObjectRef, PagePlayer,
            Playback, SceneObject, SceneWriter, Step,
        };

        fn compile_luau_envelope(source: &[u8]) -> Vec<u8> {
            nux_luau_common::set_all_flags(true);
            let mut output_size = 0;
            let output = nux_luau_compiler::functions::luau_compile::luau_compile(
                source.as_ptr().cast(),
                source.len(),
                std::ptr::null_mut(),
                &mut output_size,
            );
            assert!(!output.is_null());
            // SAFETY: luaur returns a valid buffer of `output_size` bytes.
            let bytecode = unsafe { std::slice::from_raw_parts(output.cast::<u8>(), output_size) };
            let mut envelope = Vec::with_capacity(output_size.saturating_add(1));
            envelope.push(0);
            envelope.extend_from_slice(bytecode);
            envelope
        }

        fn rstb_envelope(wgsl: &str) -> Vec<u8> {
            let put_str = |buf: &mut Vec<u8>, s: &str| {
                let len = u16::try_from(s.len()).expect("short entry name");
                buf.extend_from_slice(&len.to_le_bytes());
                buf.extend_from_slice(s.as_bytes());
            };
            let mut source = vec![2, 0];
            put_str(&mut source, "vs_main");
            put_str(&mut source, "vs_main");
            source.push(1);
            put_str(&mut source, "fs_main");
            put_str(&mut source, "fs_main");
            let wgsl_len = u32::try_from(wgsl.len()).expect("wgsl length");
            source.extend_from_slice(&wgsl_len.to_le_bytes());
            source.extend_from_slice(wgsl.as_bytes());
            let binding_map: &[u8] = &[
                0x03, 0x02, 0x0e, 0x00, 0x01, 0x00, 0x00, 0x00, 9, 0, 0, 0, 0x00, 0x00, 0x00, 0x02,
                0x00, 0xff, 0xff, 0x00, 0x00, 0xff, 0xff, 0x00, 0x00, 0x00,
            ];
            let source_len = u32::try_from(source.len()).expect("source length");
            let map_len = u32::try_from(binding_map.len()).expect("map length");
            let mut payload = vec![0];
            payload.extend_from_slice(&0x5253_5442u32.to_le_bytes());
            payload.extend_from_slice(&4u16.to_le_bytes());
            payload.extend_from_slice(&[2, 0, 0]);
            payload.extend_from_slice(&0u32.to_le_bytes());
            payload.extend_from_slice(&source_len.to_le_bytes());
            payload.push(16);
            payload.extend_from_slice(&source_len.to_le_bytes());
            payload.extend_from_slice(&map_len.to_le_bytes());
            payload.extend(source);
            payload.extend_from_slice(binding_map);
            payload
        }

        let wgsl = "@vertex fn vs_main() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); } @fragment fn fs_main() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }";
        let shader_bytes = rstb_envelope(wgsl);
        let draw_script = compile_luau_envelope(
            br#"
return function()
    return {
        init = function(self)
            self.path = Path.new()
            self.path:moveTo(Vector.xy(0, 0))
            self.path:lineTo(Vector.xy(40, 0))
            self.path:lineTo(Vector.xy(40, 30))
            self.path:close()
            self.paint = Paint.with({ style = "fill", color = Color.rgb(255, 0, 0) })
            return true
        end,
        draw = function(self, renderer)
            renderer:drawPath(self.path, self.paint)
        end,
    }
end
"#,
        );
        let broken_bytecode = [0u8, 0xff, 0xfe, 0xfd];

        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let file =
            crate::new_empty_native(&mut factory, 120.0, 80.0, None).expect("empty native surface");
        let scripted = ScriptedFile::attach_to_file(
            file.clone(),
            Arc::new(NoopScriptHostExtension),
            ScriptExecutionLimits::new(),
            None,
            None,
        )
        .expect("attach scripting VM to empty surface");

        // Double attach is refused without clobbering the live VM.
        assert!(
            ScriptedFile::attach_to_file(
                file.clone(),
                Arc::new(NoopScriptHostExtension),
                ScriptExecutionLimits::new(),
                None,
                None,
            )
            .is_err()
        );
        assert!(file.with_file(|inner| inner.scripting_vm().is_some()));

        // Register script first, then shader (order independence).
        // SAFETY: test-owned compiled Luau and RSTB bytes.
        unsafe {
            assert_eq!(
                scripted
                    .register_script_with_host_authorization("assets/draw.luau", &draw_script)
                    .expect("register script"),
                (0, true)
            );
            assert_eq!(
                scripted
                    .register_shader_with_host_authorization("assets/fx.wgsl", &shader_bytes, false)
                    .expect("register shader"),
                (1, true)
            );
            // Broken bytecode update rolls back without clobbering working script.
            assert!(
                scripted
                    .register_script_with_host_authorization("assets/draw.luau", &broken_bytecode)
                    .is_err()
            );
            // Broken new script rolls back without leaving a dangling asset behind.
            assert!(
                scripted
                    .register_script_with_host_authorization("assets/broken.luau", &broken_bytecode)
                    .is_err()
            );
        }
        assert_eq!(file.with_file(|inner| inner.assets().len()), 2);

        let kind = |name: &str| {
            nux_schema::definition_by_name(name)
                .expect("schema kind")
                .type_key
                .int
        };
        let prop = |owner: &str, name: &str| {
            let def = nux_schema::definition_by_name(owner).expect("schema owner");
            std::iter::once(def)
                .chain(
                    def.ancestors
                        .iter()
                        .filter_map(|ancestor| nux_schema::definition_by_name(ancestor)),
                )
                .flat_map(|d| d.properties)
                .find(|p| p.name == name)
                .expect("schema property")
                .key
                .int
        };

        let mut board =
            nux_runtime::ArtboardInstance::from_native(file.clone(), 0).expect("artboard");

        struct OneShotDriver(Option<Vec<Command>>);
        impl HostDriver for OneShotDriver {
            fn drive(
                &mut self,
                _round: DriverRound<'_>,
                scene: &mut SceneWriter<'_>,
            ) -> std::result::Result<(), DriverFault> {
                if let Some(commands) = self.0.take() {
                    let target = SceneObject::root(0);
                    let applied = scene
                        .apply_commands(&target, &commands)
                        .map_err(|err| DriverFault(format!("{err:?}")))?;
                    assert_eq!(applied.created, vec![1, 2, 10]);
                }
                Ok(())
            }
        }

        let player = PagePlayer::default();
        player
            .set_driver(Some(Box::new(OneShotDriver(Some(vec![
                Command::Create {
                    id: 1,
                    kind: kind("LayoutComponent"),
                    parent: Some(ObjectRef::Loaded(0)),
                    after: None,
                },
                Command::Create {
                    id: 2,
                    kind: kind("LayoutComponentStyle"),
                    parent: Some(ObjectRef::Id(1)),
                    after: None,
                },
                Command::Set {
                    object: ObjectRef::Id(1),
                    property: prop("LayoutComponent", "styleId"),
                    value: CommandValue::Id(ObjectRef::Id(2)),
                },
                Command::Create {
                    id: 10,
                    kind: kind("ScriptedDrawable"),
                    parent: Some(ObjectRef::Id(1)),
                    after: Some(ObjectRef::Id(2)),
                },
                Command::Set {
                    object: ObjectRef::Id(10),
                    property: prop("ScriptedDrawable", "scriptAssetId"),
                    value: CommandValue::Asset("assets/draw.luau".to_owned()),
                },
            ])))))
            .expect("set driver");
        let mut playback = Playback::StaticArtboard;
        player
            .step(&mut board, &mut playback, Step::default(), &[], None)
            .expect("step player with ScriptedDrawable");

        let mut renderer = factory.borrow().make_renderer();
        board.draw(&mut renderer);
        assert!(
            factory.borrow().stream().contains("drawPath"),
            "expected ScriptedDrawable drawPath after resolving context:shader, got {}",
            factory.borrow().stream()
        );
    }

    #[test]
    fn utility_module_update_refreshes_modules_cache_and_rolls_back_on_failure() {
        use nux_render_api::{PersistentFactory, RecordingFactory};

        fn compile_luau_envelope(source: &[u8]) -> Vec<u8> {
            nux_luau_common::set_all_flags(true);
            let mut output_size = 0;
            let output = nux_luau_compiler::functions::luau_compile::luau_compile(
                source.as_ptr().cast(),
                source.len(),
                std::ptr::null_mut(),
                &mut output_size,
            );
            assert!(!output.is_null());
            // SAFETY: luaur returns a valid buffer of `output_size` bytes.
            let bytecode = unsafe { std::slice::from_raw_parts(output.cast::<u8>(), output_size) };
            let mut envelope = Vec::with_capacity(output_size.saturating_add(1));
            envelope.push(0);
            envelope.extend_from_slice(bytecode);
            envelope
        }

        fn rstb_envelope(wgsl: &str) -> Vec<u8> {
            let put_str = |buf: &mut Vec<u8>, s: &str| {
                let len = u16::try_from(s.len()).expect("short entry name");
                buf.extend_from_slice(&len.to_le_bytes());
                buf.extend_from_slice(s.as_bytes());
            };
            let mut source = vec![2, 0];
            put_str(&mut source, "vs_main");
            put_str(&mut source, "vs_main");
            source.push(1);
            put_str(&mut source, "fs_main");
            put_str(&mut source, "fs_main");
            let wgsl_len = u32::try_from(wgsl.len()).expect("wgsl length");
            source.extend_from_slice(&wgsl_len.to_le_bytes());
            source.extend_from_slice(wgsl.as_bytes());
            let binding_map: &[u8] = &[
                0x03, 0x02, 0x0e, 0x00, 0x01, 0x00, 0x00, 0x00, 9, 0, 0, 0, 0x00, 0x00, 0x00, 0x02,
                0x00, 0xff, 0xff, 0x00, 0x00, 0xff, 0xff, 0x00, 0x00, 0x00,
            ];
            let source_len = u32::try_from(source.len()).expect("source length");
            let map_len = u32::try_from(binding_map.len()).expect("map length");
            let mut payload = vec![0];
            payload.extend_from_slice(&0x5253_5442u32.to_le_bytes());
            payload.extend_from_slice(&4u16.to_le_bytes());
            payload.extend_from_slice(&[2, 0, 0]);
            payload.extend_from_slice(&0u32.to_le_bytes());
            payload.extend_from_slice(&source_len.to_le_bytes());
            payload.push(16);
            payload.extend_from_slice(&source_len.to_le_bytes());
            payload.extend_from_slice(&map_len.to_le_bytes());
            payload.extend(source);
            payload.extend_from_slice(binding_map);
            payload
        }

        let util_v1 = compile_luau_envelope(b"return { value = 1 }");
        let util_v2 = compile_luau_envelope(b"return { value = 2 }");
        let util_runtime_err = compile_luau_envelope(b"error('boom')");
        let util_bad_return = compile_luau_envelope(b"return 42");
        let util_infinite_loop = compile_luau_envelope(b"while true do end");
        let broken_bytecode = [0u8, 0xff, 0xfe, 0xfd];
        let shader_bytes = rstb_envelope(
            "@vertex fn vs_main() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); } @fragment fn fs_main() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }",
        );
        let reader_script = compile_luau_envelope(
            br#"
local util = require("util")
return function()
    return {
        init = function(self) return util.value == 2 end,
        draw = function(self, renderer) end,
    }
end
"#,
        );

        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let file = crate::new_empty_native(&mut factory, 64.0, 64.0, None).expect("empty file");
        // Seed a utility module (`is_module == true`) named "util" returning `{ value = 1 }`.
        file.with_file_mut(|inner| {
            // SAFETY: test-owned compiled Luau bytecode.
            let (idx, is_new) =
                unsafe { inner.register_script_with_host_authorization("util", &util_v1) }
                    .expect("register util v1");
            assert_eq!((idx, is_new), (0, true));
            let handle = inner.assets().first().cloned().expect("util asset");
            handle.with_downcast_mut::<ScriptAsset, _>(|script| script.set_is_module(true));
        });

        let scripted = ScriptedFile::attach_to_file(
            file.clone(),
            Arc::new(NoopScriptHostExtension),
            ScriptExecutionLimits::new().with_max_interrupts_per_callback(64),
            None,
            None,
        )
        .expect("attach ScriptedFile");

        let read_util_value = || -> i64 {
            let value = scripted
                .vm()
                .registered_module("util")
                .expect("read _MODULES['util']");
            match value {
                nux_scripting::luau::Value::Table(table) => {
                    table.raw_get::<i64>("value").expect("util.value")
                }
                other => panic!("expected table in _MODULES['util'], got {other:?}"),
            }
        };
        assert_eq!(read_util_value(), 1);

        // Updating "util" replaces the cached `_MODULES["util"]` table in place.
        // SAFETY: test-owned compiled Luau bytecode.
        unsafe {
            assert_eq!(
                scripted
                    .register_script_with_host_authorization("util", &util_v2)
                    .expect("update util to v2"),
                (0, false)
            );
        }
        assert_eq!(read_util_value(), 2);

        // Every failing update rolls back both `File` and `_MODULES["util"]` (stays 2).
        for bad in [
            broken_bytecode.as_slice(),
            util_runtime_err.as_slice(),
            util_bad_return.as_slice(),
            util_infinite_loop.as_slice(),
        ] {
            // SAFETY: test-owned synthetic/compiled Luau payloads.
            let res = unsafe { scripted.register_script_with_host_authorization("util", bad) };
            assert!(res.is_err(), "failing update must return Err");
            assert_eq!(
                read_util_value(),
                2,
                "failed module update must restore previous _MODULES['util']"
            );
        }

        // Inject an unrelated broken unregistered script directly on `File`:
        // neither `register_shader` nor targeted `register_script` should fail
        // because of it, and `require("util")` sees v2 (`value == 2`).
        file.with_file_mut(|inner| {
            // SAFETY: test-owned synthetic bytes.
            let (idx, is_new) = unsafe {
                inner.register_script_with_host_authorization("unrelated_broken", &broken_bytecode)
            }
            .expect("raw File insert");
            assert_eq!((idx, is_new), (1, true));
        });
        // SAFETY: test-owned compiled Luau and RSTB payloads.
        unsafe {
            assert_eq!(
                scripted
                    .register_shader_with_host_authorization("fx.wgsl", &shader_bytes, false)
                    .expect("shader sync must not fail due to unrelated broken script"),
                (2, true)
            );
            assert_eq!(
                scripted
                    .register_script_with_host_authorization("reader.luau", &reader_script)
                    .expect("targeted script sync must not fail due to unrelated broken script"),
                (3, true)
            );
        }
        assert_eq!(read_util_value(), 2);

        // Registering a dependent script before its utility module leaves it
        // pending, and registering the utility module later retries and
        // completes the pending dependent automatically.
        let dep_consumer = compile_luau_envelope(
            br#"
local late_mod = require("late_mod")
return function()
    return {
        init = function(self) return late_mod.ready == true end,
        draw = function(self, renderer) end,
    }
end
"#,
        );
        let late_mod_bytes = compile_luau_envelope(b"return { ready = true }");
        // SAFETY: test-owned compiled Luau payloads.
        unsafe {
            assert_eq!(
                scripted
                    .register_script_with_host_authorization("consumer.luau", &dep_consumer)
                    .expect("pending consumer registers without error"),
                (4, true)
            );
        }
        let consumer_handle = file
            .with_file(|inner| inner.assets().get(4).cloned())
            .expect("consumer");
        assert!(
            consumer_handle.with_downcast::<ScriptAsset, _>(
                |s| !s.is_script_registered() && !s.has_generator()
            ) == Some(true),
            "consumer must wait while late_mod is missing"
        );
        // Seed `late_mod` as a utility module (`is_module == true`) and sync it.
        file.with_file_mut(|inner| {
            // SAFETY: test-owned compiled Luau bytecode.
            let (idx, is_new) =
                unsafe { inner.register_script_with_host_authorization("late_mod", &util_v1) }
                    .expect("insert late_mod slot");
            assert_eq!((idx, is_new), (5, true));
            let handle = inner.assets().get(5).cloned().expect("late_mod asset");
            handle.with_downcast_mut::<ScriptAsset, _>(|script| script.set_is_module(true));
        });
        // SAFETY: test-owned compiled Luau bytecode.
        unsafe {
            assert_eq!(
                scripted
                    .register_script_with_host_authorization("late_mod", &late_mod_bytes)
                    .expect("registering late_mod succeeds and unlocks consumer"),
                (5, false)
            );
        }
        assert!(
            consumer_handle
                .with_downcast::<ScriptAsset, _>(|s| s.is_script_registered() && s.has_generator())
                == Some(true),
            "registering late_mod must retry and complete pending dependent consumer.luau"
        );
    }

    #[test]
    fn retry_pending_dependents_handles_diamond_chain_and_cached_utility_replacement() {
        use nux_render_api::{PersistentFactory, RecordingFactory};

        fn compile_luau_envelope(source: &[u8]) -> Vec<u8> {
            nux_luau_common::set_all_flags(true);
            let mut output_size = 0;
            let output = nux_luau_compiler::functions::luau_compile::luau_compile(
                source.as_ptr().cast(),
                source.len(),
                std::ptr::null_mut(),
                &mut output_size,
            );
            assert!(!output.is_null());
            // SAFETY: luaur returns a valid buffer of `output_size` bytes.
            let bytecode = unsafe { std::slice::from_raw_parts(output.cast::<u8>(), output_size) };
            let mut envelope = Vec::with_capacity(output_size.saturating_add(1));
            envelope.push(0);
            envelope.extend_from_slice(bytecode);
            envelope
        }

        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let file = crate::new_empty_native(&mut factory, 64.0, 64.0, None).expect("empty file");
        let scripted = ScriptedFile::attach_to_file(
            file.clone(),
            Arc::new(NoopScriptHostExtension),
            ScriptExecutionLimits::new(),
            None,
            None,
        )
        .expect("attach ScriptedFile");

        let register_module = |name: &str, bytes: &[u8]| -> CoreHandle {
            let index = file.with_file_mut(|inner| {
                // SAFETY: test-owned compiled Luau bytecode.
                let (idx, _) =
                    unsafe { inner.register_script_with_host_authorization(name, bytes) }
                        .expect("insert module slot");
                let slot = usize::try_from(idx).expect("slot fits usize");
                let handle = inner.assets().get(slot).cloned().expect("module handle");
                handle.with_downcast_mut::<ScriptAsset, _>(|script| script.set_is_module(true));
                idx
            });
            // SAFETY: test-owned compiled Luau bytecode.
            unsafe {
                scripted
                    .register_script_with_host_authorization(name, bytes)
                    .expect("register module");
            }
            let slot = usize::try_from(index).expect("slot fits usize");
            file.with_file(|inner| inner.assets().get(slot).cloned())
                .expect("module handle")
        };

        let read_module_field = |module_name: &str, field: &str| -> i64 {
            match scripted
                .vm()
                .registered_module(module_name)
                .expect("read _MODULES")
            {
                nux_scripting::luau::Value::Table(table) => {
                    table.raw_get::<i64>(field).expect("table field")
                }
                other => panic!("expected table for _MODULES['{module_name}'], got {other:?}"),
            }
        };

        // 1. Diamond + chain:
        //    - mod_a requires mod_c then mod_b (registered BEFORE mod_b so mod_a
        //      runs first when mod_c arrives and discovers mod_b dynamically)
        //    - mod_b requires mod_c
        //    - chain_d requires mod_a
        //    - proto_p (protocol script) requires chain_d
        let mod_a = compile_luau_envelope(
            b"local c = require('mod_c'); local b = require('mod_b'); return { sum = c.val + b.val }",
        );
        let mod_b =
            compile_luau_envelope(b"local c = require('mod_c'); return { val = c.val * 10 }");
        let chain_d =
            compile_luau_envelope(b"local a = require('mod_a'); return { total = a.sum + 100 }");
        let proto_p = compile_luau_envelope(
            br#"
local d = require('chain_d')
return function()
    return {
        init = function(self) return d.total == 133 end,
        draw = function(self, renderer) end,
    }
end
"#,
        );
        let mod_c = compile_luau_envelope(b"return { val = 3 }");

        let a_handle = register_module("mod_a", &mod_a);
        let b_handle = register_module("mod_b", &mod_b);
        let d_handle = register_module("chain_d", &chain_d);
        // SAFETY: test-owned compiled Luau bytecode.
        let (p_idx, _) = unsafe {
            scripted
                .register_script_with_host_authorization("proto_p", &proto_p)
                .expect("register pending protocol")
        };
        let p_slot = usize::try_from(p_idx).expect("slot fits usize");
        let p_handle = file
            .with_file(|inner| inner.assets().get(p_slot).cloned())
            .expect("proto_p handle");
        for handle in [&a_handle, &b_handle, &d_handle, &p_handle] {
            assert_eq!(
                handle.with_downcast::<ScriptAsset, _>(ScriptAsset::is_script_registered),
                Some(false),
                "waiters must stay pending before mod_c arrives"
            );
        }

        // Registering mod_c unlocks the entire diamond + chain in one pass.
        let _c_handle = register_module("mod_c", &mod_c);
        assert_eq!(read_module_field("mod_c", "val"), 3);
        assert_eq!(read_module_field("mod_b", "val"), 30);
        assert_eq!(read_module_field("mod_a", "sum"), 33);
        assert_eq!(read_module_field("chain_d", "total"), 133);
        assert_eq!(
            p_handle
                .with_downcast::<ScriptAsset, _>(|s| s.is_script_registered() && s.has_generator()),
            Some(true),
            "protocol script at end of diamond chain must complete"
        );

        // 2. Pending utility v2 replacing cached v1 when its dependency arrives,
        //    plus rollback preserving cached v1 if a pending utility v2 errors.
        let r_v1 = compile_luau_envelope(b"return { version = 1 }");
        let r_v2 = compile_luau_envelope(
            b"local gate = require('mod_gate'); return { version = gate.ver }",
        );
        let bad_r_v1 = compile_luau_envelope(b"return { version = 10 }");
        let bad_r_v2 = compile_luau_envelope(b"local gate = require('mod_gate'); error('v2 boom')");
        let mod_gate = compile_luau_envelope(b"return { ver = 2 }");

        let _r_handle = register_module("mod_r", &r_v1);
        let _bad_r_handle = register_module("mod_bad_r", &bad_r_v1);
        assert_eq!(read_module_field("mod_r", "version"), 1);
        assert_eq!(read_module_field("mod_bad_r", "version"), 10);

        // Update both modules while mod_gate is still missing: both become pending
        // while keeping their cached v1 values live in `_MODULES`.
        // SAFETY: test-owned compiled Luau bytecode.
        unsafe {
            scripted
                .register_script_with_host_authorization("mod_r", &r_v2)
                .expect("mod_r v2 waits on mod_gate");
            scripted
                .register_script_with_host_authorization("mod_bad_r", &bad_r_v2)
                .expect("mod_bad_r v2 waits on mod_gate");
        }
        assert_eq!(
            read_module_field("mod_r", "version"),
            1,
            "cached v1 stays active while v2 is pending"
        );
        assert_eq!(
            read_module_field("mod_bad_r", "version"),
            10,
            "cached bad_r v1 stays active while v2 is pending"
        );

        // Now mod_gate arrives: mod_r v2 replaces cached v1 (version == 2),
        // while mod_bad_r v2 fails and restores cached v1 (version == 10).
        let _gate_handle = register_module("mod_gate", &mod_gate);
        assert_eq!(
            read_module_field("mod_r", "version"),
            2,
            "pending utility v2 must clear cached v1 and publish v2"
        );
        assert_eq!(
            read_module_field("mod_bad_r", "version"),
            10,
            "failed pending utility v2 must restore cached v1"
        );
    }

    #[test]
    fn retry_pending_dependents_unlocks_pcall_optional_probe_and_prioritizes_replacements() {
        use nux_render_api::{PersistentFactory, RecordingFactory};

        fn compile_luau_envelope(source: &[u8]) -> Vec<u8> {
            nux_luau_common::set_all_flags(true);
            let mut output_size = 0;
            let output = nux_luau_compiler::functions::luau_compile::luau_compile(
                source.as_ptr().cast(),
                source.len(),
                std::ptr::null_mut(),
                &mut output_size,
            );
            assert!(!output.is_null());
            // SAFETY: luaur returns a valid buffer of `output_size` bytes.
            let bytecode = unsafe { std::slice::from_raw_parts(output.cast::<u8>(), output_size) };
            let mut envelope = Vec::with_capacity(output_size.saturating_add(1));
            envelope.push(0);
            envelope.extend_from_slice(bytecode);
            envelope
        }

        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let file = crate::new_empty_native(&mut factory, 64.0, 64.0, None).expect("empty file");
        let scripted = ScriptedFile::attach_to_file(
            file.clone(),
            Arc::new(NoopScriptHostExtension),
            ScriptExecutionLimits::new(),
            None,
            None,
        )
        .expect("attach ScriptedFile");

        let register_module = |name: &str, bytes: &[u8]| -> CoreHandle {
            let index = file.with_file_mut(|inner| {
                // SAFETY: test-owned compiled Luau bytecode.
                let (idx, _) =
                    unsafe { inner.register_script_with_host_authorization(name, bytes) }
                        .expect("insert module slot");
                let slot = usize::try_from(idx).expect("slot fits usize");
                let handle = inner.assets().get(slot).cloned().expect("module handle");
                handle.with_downcast_mut::<ScriptAsset, _>(|script| script.set_is_module(true));
                idx
            });
            // SAFETY: test-owned compiled Luau bytecode.
            unsafe {
                scripted
                    .register_script_with_host_authorization(name, bytes)
                    .expect("register module");
            }
            let slot = usize::try_from(index).expect("slot fits usize");
            file.with_file(|inner| inner.assets().get(slot).cloned())
                .expect("module handle")
        };

        let read_module_field = |module_name: &str, field: &str| -> i64 {
            match scripted
                .vm()
                .registered_module(module_name)
                .expect("read _MODULES")
            {
                nux_scripting::luau::Value::Table(table) => {
                    table.raw_get::<i64>(field).expect("table field")
                }
                other => panic!("expected table for _MODULES['{module_name}'], got {other:?}"),
            }
        };

        // Case 1: Optional module probe via `pcall(require, 'opt_b')` followed
        // by required `require('req_c')` and `require('req_d')`. `opt_b` is
        // never registered, yet the waiter must still wake on `req_c` (re-indexing
        // `req_d`) and complete when `req_d` arrives.
        let opt_consumer = compile_luau_envelope(
            br#"
local ok, opt = pcall(require, 'opt_b')
local c = require('req_c')
local d = require('req_d')
return { total = (ok and opt.v or 100) + c.v + d.v }
"#,
        );
        let opt_proto = compile_luau_envelope(
            br#"
local ok, _ = pcall(require, 'opt_b')
local c = require('req_c')
return function()
    return {
        init = function(self) return (not ok) and c.v == 5 end,
        draw = function(self, renderer) end,
    }
end
"#,
        );
        let req_c = compile_luau_envelope(b"return { v = 5 }");
        let req_d = compile_luau_envelope(b"return { v = 7 }");

        let opt_consumer_handle = register_module("opt_consumer", &opt_consumer);
        // SAFETY: test-owned compiled Luau bytecode.
        let (opt_proto_idx, _) = unsafe {
            scripted
                .register_script_with_host_authorization("opt_proto", &opt_proto)
                .expect("register pending protocol with pcall probe")
        };
        let opt_proto_handle = file
            .with_file(|inner| inner.assets().get(opt_proto_idx as usize).cloned())
            .expect("opt_proto handle");
        assert_eq!(
            opt_consumer_handle.with_downcast::<ScriptAsset, _>(|s| {
                !s.is_script_registered()
                    && s.module_details().missing_dependencies().contains("opt_b")
                    && s.module_details().missing_dependencies().contains("req_c")
            }),
            Some(true),
            "pcall probe records both opt_b and req_c as missing before req_c arrives"
        );
        assert_eq!(
            opt_proto_handle.with_downcast::<ScriptAsset, _>(ScriptAsset::is_script_registered),
            Some(false)
        );

        // Registering req_c completes opt_proto immediately despite opt_b never
        // existing, and advances opt_consumer to wait on req_d.
        let _c_handle = register_module("req_c", &req_c);
        assert_eq!(
            opt_proto_handle
                .with_downcast::<ScriptAsset, _>(|s| s.is_script_registered() && s.has_generator()),
            Some(true),
            "protocol probing optional opt_b via pcall must complete when req_c arrives"
        );
        assert_eq!(
            opt_consumer_handle.with_downcast::<ScriptAsset, _>(|s| {
                !s.is_script_registered()
                    && s.module_details().missing_dependencies().contains("req_d")
            }),
            Some(true),
            "multi-hop pcall waiter must advance and index req_d after req_c arrives"
        );

        // Registering req_d completes opt_consumer despite opt_b still absent.
        let _d_handle = register_module("req_d", &req_d);
        assert_eq!(
            opt_consumer_handle.with_downcast::<ScriptAsset, _>(ScriptAsset::is_script_registered),
            Some(true)
        );
        assert_eq!(read_module_field("opt_consumer", "total"), 112);

        // Case 2: Same-wave utility replacement priority over ordinary modules.
        // - `util_b` v1 is already cached (`version = 1`).
        // - `util_a` (ordinary module, registered BEFORE `util_b` v2) requires
        //   `gate_c` then `util_b`.
        // - `util_b` v2 (pending replacement, registered AFTER `util_a`) requires
        //   `gate_c` and updates `version` to `20`.
        // When `gate_c` arrives, `util_b` v2 MUST drain before `util_a` so
        // `util_a` binds to `util_b` v2 (`seen == 22`), not stale v1 (`3`).
        let util_b_v1 = compile_luau_envelope(b"return { version = 1 }");
        let util_a = compile_luau_envelope(
            b"local c = require('gate_c'); local b = require('util_b'); return { seen = b.version + c.val }",
        );
        let util_b_v2 =
            compile_luau_envelope(b"local c = require('gate_c'); return { version = c.val * 10 }");
        let gate_c = compile_luau_envelope(b"return { val = 2 }");

        // Register util_a BEFORE util_b v1 so util_a occupies an earlier asset
        // slot index than util_b when both wake from gate_c in the same wave.
        let a_handle = register_module("util_a", &util_a);
        assert_eq!(
            a_handle.with_downcast::<ScriptAsset, _>(ScriptAsset::is_script_registered),
            Some(false)
        );
        let _b_handle = register_module("util_b", &util_b_v1);
        assert_eq!(read_module_field("util_b", "version"), 1);

        // SAFETY: test-owned compiled Luau bytecode.
        unsafe {
            scripted
                .register_script_with_host_authorization("util_b", &util_b_v2)
                .expect("util_b v2 waits on gate_c");
        }
        assert_eq!(
            read_module_field("util_b", "version"),
            1,
            "cached util_b v1 stays active until gate_c arrives"
        );

        let _gate_handle = register_module("gate_c", &gate_c);
        assert_eq!(read_module_field("util_b", "version"), 20);
        assert_eq!(
            a_handle.with_downcast::<ScriptAsset, _>(ScriptAsset::is_script_registered),
            Some(true)
        );
        assert_eq!(
            read_module_field("util_a", "seen"),
            22,
            "pending utility replacement util_b v2 must run before ordinary module util_a in the same wave"
        );
    }

    #[test]
    fn retry_pending_dependents_defers_pcall_replacement_for_pending_probe_and_skips_spurious_pcall_retries()
     {
        use nux_render_api::{PersistentFactory, RecordingFactory};

        fn compile_luau_envelope(source: &[u8]) -> Vec<u8> {
            nux_luau_common::set_all_flags(true);
            let mut output_size = 0;
            let output = nux_luau_compiler::functions::luau_compile::luau_compile(
                source.as_ptr().cast(),
                source.len(),
                std::ptr::null_mut(),
                &mut output_size,
            );
            assert!(!output.is_null());
            // SAFETY: luaur returns a valid buffer of `output_size` bytes.
            let bytecode = unsafe { std::slice::from_raw_parts(output.cast::<u8>(), output_size) };
            let mut envelope = Vec::with_capacity(output_size.saturating_add(1));
            envelope.push(0);
            envelope.extend_from_slice(bytecode);
            envelope
        }

        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let file = crate::new_empty_native(&mut factory, 64.0, 64.0, None).expect("empty file");
        let scripted = ScriptedFile::attach_to_file(
            file.clone(),
            Arc::new(NoopScriptHostExtension),
            ScriptExecutionLimits::new(),
            None,
            None,
        )
        .expect("attach ScriptedFile");

        let register_module = |name: &str, bytes: &[u8]| -> CoreHandle {
            let index = file.with_file_mut(|inner| {
                // SAFETY: test-owned compiled Luau bytecode.
                let (idx, _) =
                    unsafe { inner.register_script_with_host_authorization(name, bytes) }
                        .expect("insert module slot");
                let slot = usize::try_from(idx).expect("slot fits usize");
                let handle = inner.assets().get(slot).cloned().expect("module handle");
                handle.with_downcast_mut::<ScriptAsset, _>(|script| script.set_is_module(true));
                idx
            });
            // SAFETY: test-owned compiled Luau bytecode.
            unsafe {
                scripted
                    .register_script_with_host_authorization(name, bytes)
                    .expect("register module");
            }
            let slot = usize::try_from(index).expect("slot fits usize");
            file.with_file(|inner| inner.assets().get(slot).cloned())
                .expect("module handle")
        };

        let read_module_field = |module_name: &str, field: &str| -> i64 {
            match scripted
                .vm()
                .registered_module(module_name)
                .expect("read _MODULES")
            {
                nux_scripting::luau::Value::Table(table) => {
                    table.raw_get::<i64>(field).expect("table field")
                }
                other => panic!("expected table for _MODULES['{module_name}'], got {other:?}"),
            }
        };

        // Case 1: Replacement `util_b` v2 probes pending `mod_d` via `pcall`
        // and requires `gate_c`, while `mod_d` requires `gate_c` and earlier
        // ordinary utility `util_a` requires `gate_c` then `util_b`.
        // When `gate_c` arrives:
        //   1. `mod_d` runs first (`bonus == 200`),
        //   2. `util_b` v2 promotes to Phase 1 and runs second (`version == 202`),
        //   3. `util_a` runs third and observes `util_b` v2 (`seen == 204`).
        let util_a = compile_luau_envelope(
            b"local c = require('gate_c'); local b = require('util_b'); return { seen = b.version + c.val }",
        );
        let util_b_v1 = compile_luau_envelope(b"return { version = 1 }");
        let mod_d =
            compile_luau_envelope(b"local c = require('gate_c'); return { bonus = c.val * 100 }");
        let util_b_v2 = compile_luau_envelope(
            br#"
local ok, d = pcall(require, 'mod_d')
local c = require('gate_c')
return { version = (ok and d.bonus or 10) + c.val }
"#,
        );
        let gate_c = compile_luau_envelope(b"return { val = 2 }");

        let a_handle = register_module("util_a", &util_a);
        let _b_handle = register_module("util_b", &util_b_v1);
        let d_handle = register_module("mod_d", &mod_d);
        assert_eq!(
            d_handle.with_downcast::<ScriptAsset, _>(ScriptAsset::is_script_registered),
            Some(false)
        );
        // SAFETY: test-owned compiled Luau bytecode.
        unsafe {
            scripted
                .register_script_with_host_authorization("util_b", &util_b_v2)
                .expect("util_b v2 waits on gate_c");
        }
        assert_eq!(read_module_field("util_b", "version"), 1);

        let _gate_handle = register_module("gate_c", &gate_c);
        assert_eq!(read_module_field("mod_d", "bonus"), 200);
        assert_eq!(
            read_module_field("util_b", "version"),
            202,
            "deferred replacement util_b v2 must wait for same-wave pending mod_d before executing"
        );
        assert_eq!(
            a_handle.with_downcast::<ScriptAsset, _>(ScriptAsset::is_script_registered),
            Some(true)
        );
        assert_eq!(
            read_module_field("util_a", "seen"),
            204,
            "ordinary module util_a must still observe freshly replaced util_b v2"
        );

        // Case 2: `probe_consumer` probes P0..P7 with `pcall(require, ...)` and
        // blocks on uncaught `require('gate_g')`. Registering P0..P7 one by one
        // must trigger ZERO spurious retries of `probe_consumer` (O(N), not O(N^2)).
        let counter = compile_luau_envelope(b"return { runs = 0 }");
        let _counter_handle = register_module("counter", &counter);
        let probe_consumer = compile_luau_envelope(
            br#"
local counter = require('counter')
counter.runs = counter.runs + 1
local ok0, p0 = pcall(require, 'p0')
local ok1, _  = pcall(require, 'p1')
local ok2, _  = pcall(require, 'p2')
local ok3, _  = pcall(require, 'p3')
local ok4, _  = pcall(require, 'p4')
local ok5, _  = pcall(require, 'p5')
local ok6, _  = pcall(require, 'p6')
local ok7, p7 = pcall(require, 'p7')
local g = require('gate_g')
return { sum = g.v + (ok0 and p0.v or 0) + (ok7 and p7.v or 0) }
"#,
        );
        let probe_consumer_handle = register_module("probe_consumer", &probe_consumer);
        assert_eq!(read_module_field("counter", "runs"), 1);
        assert_eq!(
            probe_consumer_handle.with_downcast::<ScriptAsset, _>(|s| {
                s.module_details().blocking_dependency().map(str::to_owned)
            }),
            Some(Some("gate_g".to_string())),
            "blocking_dependency must record only the uncaught require('gate_g')"
        );

        for i in 0..8 {
            let name = format!("p{i}");
            let src = format!("return {{ v = {} }}", (i + 1) * 10);
            let bytes = compile_luau_envelope(src.as_bytes());
            let _ = register_module(&name, &bytes);
            assert_eq!(
                read_module_field("counter", "runs"),
                1,
                "arriving pcall-only probe {name} must NOT spuriously re-run probe_consumer"
            );
        }

        let gate_g = compile_luau_envelope(b"return { v = 1 }");
        let _ = register_module("gate_g", &gate_g);
        assert_eq!(
            read_module_field("counter", "runs"),
            2,
            "probe_consumer must run exactly once when blocking gate_g arrives"
        );
        assert_eq!(read_module_field("probe_consumer", "sum"), 91);

        // Case 3: Caught `pcall(require, ...)` followed by an unrelated runtime
        // error has no blocking dependency and must fail + roll back cleanly.
        let bad_after_pcall = compile_luau_envelope(
            b"local _ = pcall(require, 'never_registered'); error('unrelated boom')",
        );
        // SAFETY: test-owned compiled Luau bytecode.
        let err = unsafe {
            scripted.register_script_with_host_authorization("bad_after_pcall", &bad_after_pcall)
        };
        assert!(
            err.is_err(),
            "unrelated runtime error after pcall(require, ...) must return Err instead of staying pending"
        );
    }

    #[test]
    fn registration_handles_batch_pcall_pass2_blocked_probe_replacement_and_wrapped_rethrow() {
        use nux_render_api::{PersistentFactory, RecordingFactory};

        fn compile_luau_envelope(source: &[u8]) -> Vec<u8> {
            nux_luau_common::set_all_flags(true);
            let mut output_size = 0;
            let output = nux_luau_compiler::functions::luau_compile::luau_compile(
                source.as_ptr().cast(),
                source.len(),
                std::ptr::null_mut(),
                &mut output_size,
            );
            assert!(!output.is_null());
            // SAFETY: luaur returns a valid buffer of `output_size` bytes.
            let bytecode = unsafe { std::slice::from_raw_parts(output.cast::<u8>(), output_size) };
            let mut envelope = Vec::with_capacity(output_size.saturating_add(1));
            envelope.push(0);
            envelope.extend_from_slice(bytecode);
            envelope
        }

        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let file = crate::new_empty_native(&mut factory, 64.0, 64.0, None).expect("empty file");

        // Case 1 (batch pass 2): pre-populate `[batch_a, batch_a2, batch_c]` on
        // `File` before attaching `ScriptedFile`:
        // - `batch_a` runs `pcall(require, 'opt_b'); require('batch_c')` ->
        //   must complete in pass 2 of the initial batch even though `opt_b` is
        //   absent.
        // - `batch_a2` runs `pcall(require, 'opt_b'); require('batch_c'); require('late_d')`
        //   -> must advance in pass 2 past `batch_c` so its blocking dependency
        //   becomes `late_d`, and complete later when `late_d` is registered.
        let batch_a = compile_luau_envelope(
            br#"
local ok, opt = pcall(require, 'opt_b')
local c = require('batch_c')
return { val = (ok and opt.v or 10) + c.v }
"#,
        );
        let batch_a2 = compile_luau_envelope(
            br#"
local ok, opt = pcall(require, 'opt_b')
local c = require('batch_c')
local d = require('late_d')
return { val = (ok and opt.v or 100) + c.v + d.v }
"#,
        );
        let batch_c = compile_luau_envelope(b"return { v = 5 }");
        let (a_idx, a2_idx) = file.with_file_mut(|inner| {
            let mut insert_mod = |name: &str, bytes: &[u8]| -> usize {
                // SAFETY: test-owned compiled Luau bytecode.
                let (idx, _) =
                    unsafe { inner.register_script_with_host_authorization(name, bytes) }
                        .expect("insert pre-attach module");
                let slot = usize::try_from(idx).expect("slot fits usize");
                let handle = inner.assets().get(slot).cloned().expect("module handle");
                handle.with_downcast_mut::<ScriptAsset, _>(|script| script.set_is_module(true));
                slot
            };
            let a = insert_mod("batch_a", &batch_a);
            let a2 = insert_mod("batch_a2", &batch_a2);
            let _c = insert_mod("batch_c", &batch_c);
            (a, a2)
        });

        let scripted = ScriptedFile::attach_to_file(
            file.clone(),
            Arc::new(NoopScriptHostExtension),
            ScriptExecutionLimits::new(),
            None,
            None,
        )
        .expect("attach ScriptedFile");

        let read_module_field = |module_name: &str, field: &str| -> i64 {
            match scripted
                .vm()
                .registered_module(module_name)
                .expect("read _MODULES")
            {
                nux_scripting::luau::Value::Table(table) => {
                    table.raw_get::<i64>(field).expect("table field")
                }
                other => panic!("expected table for _MODULES['{module_name}'], got {other:?}"),
            }
        };
        let register_module = |name: &str, bytes: &[u8]| -> CoreHandle {
            let index = file.with_file_mut(|inner| {
                // SAFETY: test-owned compiled Luau bytecode.
                let (idx, _) =
                    unsafe { inner.register_script_with_host_authorization(name, bytes) }
                        .expect("insert module slot");
                let slot = usize::try_from(idx).expect("slot fits usize");
                let handle = inner.assets().get(slot).cloned().expect("module handle");
                handle.with_downcast_mut::<ScriptAsset, _>(|script| script.set_is_module(true));
                idx
            });
            // SAFETY: test-owned compiled Luau bytecode.
            unsafe {
                scripted
                    .register_script_with_host_authorization(name, bytes)
                    .expect("register module");
            }
            let slot = usize::try_from(index).expect("slot fits usize");
            file.with_file(|inner| inner.assets().get(slot).cloned())
                .expect("module handle")
        };

        let a_handle = file
            .with_file(|inner| inner.assets().get(a_idx).cloned())
            .expect("batch_a");
        let a2_handle = file
            .with_file(|inner| inner.assets().get(a2_idx).cloned())
            .expect("batch_a2");
        assert_eq!(
            a_handle.with_downcast::<ScriptAsset, _>(ScriptAsset::is_script_registered),
            Some(true),
            "batch pass 2 must run batch_a once batch_c completes even while optional opt_b is absent"
        );
        assert_eq!(read_module_field("batch_a", "val"), 15);
        assert_eq!(
            a2_handle.with_downcast::<ScriptAsset, _>(|s| {
                (
                    s.is_script_registered(),
                    s.module_details().blocking_dependency().map(str::to_owned),
                )
            }),
            Some((false, Some("late_d".to_string()))),
            "batch pass 2 must advance batch_a2 from batch_c to its next blocker late_d"
        );
        let late_d = compile_luau_envelope(b"return { v = 7 }");
        let _ = register_module("late_d", &late_d);
        assert_eq!(
            a2_handle.with_downcast::<ScriptAsset, _>(ScriptAsset::is_script_registered),
            Some(true)
        );
        assert_eq!(read_module_field("batch_a2", "val"), 112);

        // Case 2 (deferred replacement ahead of ready ordinary module when
        // probed pending module D is permanently blocked on missing F):
        // - `dep_a` (earlier slot): `require('gate_x'); require('rep_b')`
        // - `rep_b` v1: cached (`version = 1`)
        // - `blocked_d`: `require('missing_f')` (stays blocked when `gate_x` arrives)
        // - `rep_b` v2: `pcall(require, 'blocked_d'); require('gate_x')`
        // When `gate_x` arrives, `rep_b` v2 must drain from `deferred_replacements`
        // BEFORE `dep_a` (`ready_modules`) so `dep_a` observes `rep_b` v2 (`24`),
        // not stale `rep_b` v1 (`3`).
        let dep_a = compile_luau_envelope(
            b"local x = require('gate_x'); local b = require('rep_b'); return { seen = b.version + x.val }",
        );
        let rep_b_v1 = compile_luau_envelope(b"return { version = 1 }");
        let blocked_d =
            compile_luau_envelope(b"local f = require('missing_f'); return { bonus = f.v }");
        let rep_b_v2 = compile_luau_envelope(
            br#"
local ok, d = pcall(require, 'blocked_d')
local x = require('gate_x')
return { version = (ok and d.bonus or 20) + x.val }
"#,
        );
        let gate_x = compile_luau_envelope(b"return { val = 2 }");

        let dep_a_handle = register_module("dep_a", &dep_a);
        let _rep_b_handle = register_module("rep_b", &rep_b_v1);
        let blocked_d_handle = register_module("blocked_d", &blocked_d);
        assert_eq!(
            blocked_d_handle.with_downcast::<ScriptAsset, _>(ScriptAsset::is_script_registered),
            Some(false)
        );
        // SAFETY: test-owned compiled Luau bytecode.
        unsafe {
            scripted
                .register_script_with_host_authorization("rep_b", &rep_b_v2)
                .expect("rep_b v2 waits on gate_x");
        }
        assert_eq!(read_module_field("rep_b", "version"), 1);

        let _ = register_module("gate_x", &gate_x);
        assert_eq!(read_module_field("rep_b", "version"), 22);
        assert_eq!(
            dep_a_handle.with_downcast::<ScriptAsset, _>(ScriptAsset::is_script_registered),
            Some(true)
        );
        assert_eq!(
            read_module_field("dep_a", "seen"),
            24,
            "deferred replacement rep_b v2 must run before ready ordinary module dep_a when probed blocked_d stays blocked"
        );

        // Case 3 (wrapped/annotated rethrow of `pcall(require, ...)`):
        let wrapped = compile_luau_envelope(
            br#"
local ok, res = pcall(require, 'wrapped_dep')
if not ok then
    error(res .. ' (required by wrapped)')
end
return { total = res.v + 1 }
"#,
        );
        let wrapped_handle = register_module("wrapped", &wrapped);
        assert_eq!(
            wrapped_handle.with_downcast::<ScriptAsset, _>(|s| {
                (
                    s.is_script_registered(),
                    s.module_details().blocking_dependency().map(str::to_owned),
                )
            }),
            Some((false, Some("wrapped_dep".to_string()))),
            "annotated rethrow of require error must preserve blocking_dependency"
        );
        let wrapped_dep = compile_luau_envelope(b"return { v = 41 }");
        let _ = register_module("wrapped_dep", &wrapped_dep);
        assert_eq!(
            wrapped_handle.with_downcast::<ScriptAsset, _>(ScriptAsset::is_script_registered),
            Some(true)
        );
        assert_eq!(read_module_field("wrapped", "total"), 42);
    }

    #[test]
    fn retry_pending_dependents_promotes_dynamically_discovered_replacement_prereq() {
        use nux_render_api::{PersistentFactory, RecordingFactory};

        fn compile_luau_envelope(source: &[u8]) -> Vec<u8> {
            nux_luau_common::set_all_flags(true);
            let mut output_size = 0;
            let output = nux_luau_compiler::functions::luau_compile::luau_compile(
                source.as_ptr().cast(),
                source.len(),
                std::ptr::null_mut(),
                &mut output_size,
            );
            assert!(!output.is_null());
            // SAFETY: luaur returns a valid buffer of `output_size` bytes.
            let bytecode = unsafe { std::slice::from_raw_parts(output.cast::<u8>(), output_size) };
            let mut envelope = Vec::with_capacity(output_size.saturating_add(1));
            envelope.push(0);
            envelope.extend_from_slice(bytecode);
            envelope
        }

        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let file = crate::new_empty_native(&mut factory, 64.0, 64.0, None).expect("empty file");
        let scripted = ScriptedFile::attach_to_file(
            file.clone(),
            Arc::new(NoopScriptHostExtension),
            ScriptExecutionLimits::new(),
            None,
            None,
        )
        .expect("attach ScriptedFile");

        let register_module = |name: &str, bytes: &[u8]| -> CoreHandle {
            let index = file.with_file_mut(|inner| {
                // SAFETY: test-owned compiled Luau bytecode.
                let (idx, _) =
                    unsafe { inner.register_script_with_host_authorization(name, bytes) }
                        .expect("insert module slot");
                let slot = usize::try_from(idx).expect("slot fits usize");
                let handle = inner.assets().get(slot).cloned().expect("module handle");
                handle.with_downcast_mut::<ScriptAsset, _>(|script| script.set_is_module(true));
                idx
            });
            // SAFETY: test-owned compiled Luau bytecode.
            unsafe {
                scripted
                    .register_script_with_host_authorization(name, bytes)
                    .expect("register module");
            }
            let slot = usize::try_from(index).expect("slot fits usize");
            file.with_file(|inner| inner.assets().get(slot).cloned())
                .expect("module handle")
        };

        let read_module_field = |module_name: &str, field: &str| -> i64 {
            match scripted
                .vm()
                .registered_module(module_name)
                .expect("read _MODULES")
            {
                nux_scripting::luau::Value::Table(table) => {
                    table.raw_get::<i64>(field).expect("table field")
                }
                other => panic!("expected table for _MODULES['{module_name}'], got {other:?}"),
            }
        };

        // - `util_a` (earliest slot): requires `gate_c` then `util_b`
        // - `util_b` v1: cached (`version = 1`)
        // - `mod_d`: requires `gate_c` THEN `mod_e` (so `mod_e` is discovered
        //   dynamically ONLY after `gate_c` arrives!)
        // - `mod_e`: requires `gate_c` (initially queued in `ready_modules`)
        // - `util_b` v2: probes `pcall(require, 'mod_d')` then requires `gate_c`
        //
        // When `gate_c` arrives:
        //   1. `mod_d` runs first, fails on `mod_e`, and BFS promotes already-queued
        //      `mod_e` from `ready_modules` -> `ready_replacement_prereqs`!
        //   2. `mod_e` runs BEFORE deferred `util_b` v2 -> unlocks `mod_d`.
        //   3. `mod_d` completes (`bonus == 200`) -> promotes `util_b` v2 to
        //      `ready_replacements`.
        //   4. `util_b` v2 runs and observes `mod_d` (`version == 202`, NOT fallback `12`).
        //   5. `util_a` runs last and observes `util_b` v2 (`seen == 204`).
        let util_a = compile_luau_envelope(
            b"local c = require('gate_c'); local b = require('util_b'); return { seen = b.version + c.val }",
        );
        let util_b_v1 = compile_luau_envelope(b"return { version = 1 }");
        let mod_d = compile_luau_envelope(
            b"local c = require('gate_c'); local e = require('mod_e'); return { bonus = c.val * e.factor }",
        );
        let mod_e =
            compile_luau_envelope(b"local c = require('gate_c'); return { factor = c.val * 50 }");
        let util_b_v2 = compile_luau_envelope(
            br#"
local ok, d = pcall(require, 'mod_d')
local c = require('gate_c')
return { version = (ok and d.bonus or 10) + c.val }
"#,
        );
        let gate_c = compile_luau_envelope(b"return { val = 2 }");

        let a_handle = register_module("util_a", &util_a);
        let _b_handle = register_module("util_b", &util_b_v1);
        let d_handle = register_module("mod_d", &mod_d);
        let e_handle = register_module("mod_e", &mod_e);
        assert_eq!(
            d_handle.with_downcast::<ScriptAsset, _>(ScriptAsset::is_script_registered),
            Some(false)
        );
        assert_eq!(
            e_handle.with_downcast::<ScriptAsset, _>(ScriptAsset::is_script_registered),
            Some(false)
        );
        // SAFETY: test-owned compiled Luau bytecode.
        unsafe {
            scripted
                .register_script_with_host_authorization("util_b", &util_b_v2)
                .expect("util_b v2 waits on gate_c");
        }
        assert_eq!(read_module_field("util_b", "version"), 1);

        let _ = register_module("gate_c", &gate_c);
        assert_eq!(read_module_field("mod_e", "factor"), 100);
        assert_eq!(read_module_field("mod_d", "bonus"), 200);
        assert_eq!(
            read_module_field("util_b", "version"),
            202,
            "dynamically discovered prereq mod_e must be promoted ahead of deferred replacement util_b v2"
        );
        assert_eq!(
            a_handle.with_downcast::<ScriptAsset, _>(ScriptAsset::is_script_registered),
            Some(true)
        );
        assert_eq!(read_module_field("util_a", "seen"), 204);
    }

    #[test]
    fn retry_pending_dependents_promotes_transitive_deferred_prereqs_dependency_first() {
        use nux_render_api::{PersistentFactory, RecordingFactory};

        fn compile_luau_envelope(source: &[u8]) -> Vec<u8> {
            nux_luau_common::set_all_flags(true);
            let mut output_size = 0;
            let output = nux_luau_compiler::functions::luau_compile::luau_compile(
                source.as_ptr().cast(),
                source.len(),
                std::ptr::null_mut(),
                &mut output_size,
            );
            assert!(!output.is_null());
            // SAFETY: luaur returns a valid buffer of `output_size` bytes.
            let bytecode = unsafe { std::slice::from_raw_parts(output.cast::<u8>(), output_size) };
            let mut envelope = Vec::with_capacity(output_size.saturating_add(1));
            envelope.push(0);
            envelope.extend_from_slice(bytecode);
            envelope
        }

        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let file = crate::new_empty_native(&mut factory, 64.0, 64.0, None).expect("empty file");
        let scripted = ScriptedFile::attach_to_file(
            file.clone(),
            Arc::new(NoopScriptHostExtension),
            ScriptExecutionLimits::new(),
            None,
            None,
        )
        .expect("attach ScriptedFile");

        let register_module = |name: &str, bytes: &[u8]| -> CoreHandle {
            let index = file.with_file_mut(|inner| {
                // SAFETY: test-owned compiled Luau bytecode.
                let (idx, _) =
                    unsafe { inner.register_script_with_host_authorization(name, bytes) }
                        .expect("insert module slot");
                let slot = usize::try_from(idx).expect("slot fits usize");
                let handle = inner.assets().get(slot).cloned().expect("module handle");
                handle.with_downcast_mut::<ScriptAsset, _>(|script| script.set_is_module(true));
                idx
            });
            // SAFETY: test-owned compiled Luau bytecode.
            unsafe {
                scripted
                    .register_script_with_host_authorization(name, bytes)
                    .expect("register module");
            }
            let slot = usize::try_from(index).expect("slot fits usize");
            file.with_file(|inner| inner.assets().get(slot).cloned())
                .expect("module handle")
        };

        let read_module_field = |module_name: &str, field: &str| -> i64 {
            match scripted
                .vm()
                .registered_module(module_name)
                .expect("read _MODULES")
            {
                nux_scripting::luau::Value::Table(table) => {
                    table.raw_get::<i64>(field).expect("table field")
                }
                other => panic!("expected table for _MODULES['{module_name}'], got {other:?}"),
            }
        };

        // Transitive deferred prerequisite chain + diamond:
        // - `mod_g`: blocked on permanently missing `missing_h`
        // - `mod_f`: `pcall(require, 'mod_g'); require('gate_c')` -> returns `42`
        // - `mod_m`: `pcall(require, 'mod_f'); require('gate_c')` -> returns `f.val + 10` (52)
        // - `mod_e`: `pcall(require, 'mod_f'); pcall(require, 'mod_m'); require('gate_c')`
        //            -> returns `f.val + m.val` (94)
        // - `mod_d`: `require('gate_c'); require('mod_e')` -> returns `e.val` (94)
        // - `util_b` v1: cached (`val = 1`)
        // - `util_b` v2: `pcall(require, 'mod_d'); require('gate_c')` -> returns `d.val` (94, NOT fallback 0)
        //
        // When `gate_c` arrives, `mod_d` runs first, fails on `mod_e`, and BFS
        // discovers `mod_e -> {mod_f, mod_m}`, `mod_m -> mod_f`. Dependency-first
        // DFS post-order must enqueue `mod_f` before `mod_m` and `mod_m` before
        // `mod_e` into `deferred_replacement_prereqs` so `mod_e`, `mod_d`, and
        // `util_b` v2 all observe `mod_f = 42` and `mod_m = 52` (`94`).
        let mod_g = compile_luau_envelope(b"local h = require('missing_h'); return { val = h.v }");
        let mod_f = compile_luau_envelope(
            b"local ok, g = pcall(require, 'mod_g'); local _ = require('gate_c'); return { val = ok and g.val or 42 }",
        );
        let mod_m = compile_luau_envelope(
            b"local ok, f = pcall(require, 'mod_f'); local _ = require('gate_c'); return { val = (ok and f.val or 0) + 10 }",
        );
        let mod_e = compile_luau_envelope(
            br#"
local ok_f, f = pcall(require, 'mod_f')
local ok_m, m = pcall(require, 'mod_m')
local _ = require('gate_c')
return { val = (ok_f and f.val or 0) + (ok_m and m.val or 0) }
"#,
        );
        let mod_d = compile_luau_envelope(
            b"local _ = require('gate_c'); local e = require('mod_e'); return { val = e.val }",
        );
        let util_b_v1 = compile_luau_envelope(b"return { val = 1 }");
        let util_b_v2 = compile_luau_envelope(
            b"local ok, d = pcall(require, 'mod_d'); local _ = require('gate_c'); return { val = ok and d.val or 0 }",
        );
        let gate_c = compile_luau_envelope(b"return { ok = true }");

        let _g = register_module("mod_g", &mod_g);
        let _f = register_module("mod_f", &mod_f);
        let _m = register_module("mod_m", &mod_m);
        let _e = register_module("mod_e", &mod_e);
        let _d = register_module("mod_d", &mod_d);
        let _b = register_module("util_b", &util_b_v1);
        // SAFETY: test-owned compiled Luau bytecode.
        unsafe {
            scripted
                .register_script_with_host_authorization("util_b", &util_b_v2)
                .expect("util_b v2 waits on gate_c");
        }
        assert_eq!(read_module_field("util_b", "val"), 1);

        let _c = register_module("gate_c", &gate_c);
        assert_eq!(read_module_field("mod_f", "val"), 42);
        assert_eq!(read_module_field("mod_m", "val"), 52);
        assert_eq!(
            read_module_field("mod_e", "val"),
            94,
            "transitive deferred prereqs mod_f and mod_m must run before mod_e"
        );
        assert_eq!(read_module_field("mod_d", "val"), 94);
        assert_eq!(
            read_module_field("util_b", "val"),
            94,
            "deferred replacement util_b v2 must observe mod_d populated from mod_e -> mod_m -> mod_f"
        );
    }

    #[cfg(any(feature = "ore-metal-authored-msl", feature = "android-authored-wgsl"))]
    #[test]
    fn attach_to_file_with_trusted_native_shaders_mints_provenance_for_pre_registered_shaders() {
        use nux_render_api::{
            ColorInt, FillRule, GpuCanvasError, GpuCanvasShader, GpuCanvasShaderProfile,
            ImageDecodeError, PersistentFactory, RawPath, RecordingFactory, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderGpuCanvasShader, RenderImage, RenderPaint,
            RenderPath, RenderShader,
        };
        use nux_runtime::page_player::{Command, CommandValue, ObjectRef};
        use nux_schema::definition_by_name;
        use std::cell::Cell;

        struct DummyGpuShader(nux_ore_metal::gpu_resource::AnyResourceHandle);
        impl RenderGpuCanvasShader for DummyGpuShader {
            fn ore_shader_entry(
                &self,
                _stage: nux_render_api::GpuCanvasShaderStage,
                _physical_entry: &str,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                Some(self.0.clone())
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
        }

        struct NativeShaderProbeFactory {
            inner: RecordingFactory,
            shader_creations: Rc<Cell<usize>>,
            gpu: runtime_test_support::recording_gpu::RecordingGpu,
        }

        impl Factory for NativeShaderProbeFactory {
            fn is_render_context(&self) -> bool {
                true
            }
            fn ore(&mut self) -> Option<nux_render_api::OreContextHandle> {
                Some(self.gpu.context.clone())
            }
            fn gpu_canvas_shader_profile(&self) -> GpuCanvasShaderProfile {
                #[cfg(feature = "ore-metal-authored-msl")]
                {
                    GpuCanvasShaderProfile::TrustedAppleMetal
                }
                #[cfg(all(
                    not(feature = "ore-metal-authored-msl"),
                    feature = "android-authored-wgsl"
                ))]
                {
                    GpuCanvasShaderProfile::WebGpu
                }
            }
            fn make_render_buffer(
                &mut self,
                buffer_type: RenderBufferType,
                flags: RenderBufferFlags,
                size_in_bytes: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner
                    .make_render_buffer(buffer_type, flags, size_in_bytes)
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
            fn make_render_path(
                &mut self,
                path: RawPath,
                fill_rule: FillRule,
            ) -> Box<dyn RenderPath> {
                self.inner.make_render_path(path, fill_rule)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> std::result::Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
            fn make_gpu_canvas_shader(
                &mut self,
                shader: &GpuCanvasShader,
            ) -> std::result::Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
                let id = self.shader_creations.get() + 1;
                self.shader_creations.set(id);
                Ok(Arc::new(DummyGpuShader(self.gpu.shader(id as u64, shader))))
            }
            fn make_gpu_canvas_shader_artifact(
                &mut self,
                shader: &nux_render_api::GpuCanvasShaderArtifact,
            ) -> std::result::Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
                let id = self.shader_creations.get() + 1;
                self.shader_creations.set(id);
                let dummy = GpuCanvasShader {
                    source: String::new(),
                    entries: shader.entries().to_vec(),
                    bindings: Vec::new(),
                    binding_map_bytes: Arc::from(&[][..]),
                    entry_binding_bytes: Arc::from(&[][..]),
                    shader_asset_id: 0,
                    texture_sampler_pairs: Vec::new(),
                };
                Ok(Arc::new(DummyGpuShader(self.gpu.shader(id as u64, &dummy))))
            }
        }

        fn native_shader_payload() -> Vec<u8> {
            #[cfg(feature = "ore-metal-authored-msl")]
            {
                runtime_test_support::authored_msl_gpu_canvas::shader_payload()
            }
            #[cfg(all(
                not(feature = "ore-metal-authored-msl"),
                feature = "android-authored-wgsl"
            ))]
            {
                const WGSL: &str = r#"
@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
}
@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}
"#;
                const BINDING_MAP: &[u8] = &[
                    0x03, 0x02, 0x0e, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                ];
                let put_str = |buf: &mut Vec<u8>, s: &str| {
                    buf.extend_from_slice(&(s.len() as u16).to_le_bytes());
                    buf.extend_from_slice(s.as_bytes());
                };
                let mut source = vec![2, 0];
                put_str(&mut source, "vs_main");
                put_str(&mut source, "vs_main");
                source.push(1);
                put_str(&mut source, "fs_main");
                put_str(&mut source, "fs_main");
                source.extend_from_slice(&(WGSL.len() as u32).to_le_bytes());
                source.extend_from_slice(WGSL.as_bytes());

                let mut payload = vec![0];
                payload.extend_from_slice(&0x5253_5442u32.to_le_bytes());
                payload.extend_from_slice(&4u16.to_le_bytes());
                payload.extend_from_slice(&[2, 0, 0]);
                payload.extend_from_slice(&0u32.to_le_bytes());
                payload.extend_from_slice(&(source.len() as u32).to_le_bytes());
                payload.push(16);
                payload.extend_from_slice(&(source.len() as u32).to_le_bytes());
                payload.extend_from_slice(&(BINDING_MAP.len() as u32).to_le_bytes());
                payload.extend(source);
                payload.extend_from_slice(BINDING_MAP);
                payload
            }
        }

        fn compile_luau_envelope(source: &[u8]) -> Vec<u8> {
            nux_luau_common::set_all_flags(true);
            let mut size = 0;
            let output = nux_luau_compiler::functions::luau_compile::luau_compile(
                source.as_ptr().cast(),
                source.len(),
                std::ptr::null_mut(),
                &mut size,
            );
            assert!(!output.is_null());
            let mut payload = vec![0];
            // SAFETY: luaur returns a valid allocation of `size` bytes.
            payload.extend_from_slice(unsafe { std::slice::from_raw_parts(output.cast(), size) });
            payload
        }

        fn prop_key(owner: &str, name: &str) -> u16 {
            let def = definition_by_name(owner).expect("schema owner");
            std::iter::once(def)
                .chain(
                    def.ancestors
                        .iter()
                        .filter_map(|ancestor| definition_by_name(ancestor)),
                )
                .flat_map(|d| d.properties)
                .find(|p| p.name == name)
                .expect("schema property")
                .key
                .int
        }

        let probe_shader_lookup = |file: &RuntimeFileHandle, script_name: &str| -> bool {
            use nux_runtime::page_player::{
                DriverFault, DriverRound, HostDriver, PagePlayer, Playback, SceneObject,
                SceneWriter, Step,
            };

            struct OneShotDriver(Option<Vec<Command>>);
            impl HostDriver for OneShotDriver {
                fn drive(
                    &mut self,
                    _round: DriverRound<'_>,
                    scene: &mut SceneWriter<'_>,
                ) -> std::result::Result<(), DriverFault> {
                    if let Some(commands) = self.0.take() {
                        let target = SceneObject::root(0);
                        scene
                            .apply_commands(&target, &commands)
                            .map_err(|err| DriverFault(format!("{err:?}")))?;
                    }
                    Ok(())
                }
            }

            let mut instance =
                crate::ArtboardInstance::from_native(file.clone(), 0).expect("artboard instance");
            let kind = |name: &str| definition_by_name(name).expect("type").type_key.int;
            let commands = vec![
                Command::Create {
                    id: 1,
                    kind: kind("LayoutComponent"),
                    parent: Some(ObjectRef::Loaded(0)),
                    after: None,
                },
                Command::Create {
                    id: 2,
                    kind: kind("LayoutComponentStyle"),
                    parent: Some(ObjectRef::Id(1)),
                    after: None,
                },
                Command::Set {
                    object: ObjectRef::Id(1),
                    property: prop_key("LayoutComponent", "styleId"),
                    value: CommandValue::Id(ObjectRef::Id(2)),
                },
                Command::Create {
                    id: 10,
                    kind: kind("ScriptedDrawable"),
                    parent: Some(ObjectRef::Id(1)),
                    after: Some(ObjectRef::Id(2)),
                },
                Command::Set {
                    object: ObjectRef::Id(10),
                    property: prop_key("ScriptedDrawable", "scriptAssetId"),
                    value: CommandValue::Asset(script_name.to_owned()),
                },
            ];
            let player = PagePlayer::default();
            player
                .set_driver(Some(Box::new(OneShotDriver(Some(commands)))))
                .expect("set driver");
            let mut playback = Playback::StaticArtboard;
            player
                .step(&mut instance, &mut playback, Step::default(), &[], None)
                .expect("step");
            (0..instance.object_count())
                .filter_map(|i| instance.object_handle(i))
                .filter_map(|obj| {
                    obj.with_downcast::<crate::ScriptedDrawable, _>(|drawable| {
                        drawable.scripted.self_ref() != 0
                    })
                })
                .any(|ok| ok)
        };

        let shader_creations = Rc::new(Cell::new(0));
        let gpu = {
            #[cfg(feature = "ore-metal-authored-msl")]
            {
                runtime_test_support::recording_gpu::RecordingGpu::with_shader_target(
                    nux_ore_metal::context::ShaderTarget::msl,
                )
            }
            #[cfg(all(
                not(feature = "ore-metal-authored-msl"),
                feature = "android-authored-wgsl"
            ))]
            {
                runtime_test_support::recording_gpu::RecordingGpu::new()
            }
        };
        let mut factory = PersistentFactory::new(NativeShaderProbeFactory {
            inner: RecordingFactory::new(),
            shader_creations: Rc::clone(&shader_creations),
            gpu,
        });
        let file = crate::new_empty_native(&mut factory, 64.0, 64.0, None).expect("empty file");
        let shader_bytes = native_shader_payload();
        let probe_a_script = compile_luau_envelope(
            br#"
return function(context)
    local shader = context:shader("a.wgsl")
    assert(shader ~= nil, "a.wgsl requires native shader provenance")
    return { draw = function(self, renderer) end }
end
"#,
        );
        let probe_b_script = compile_luau_envelope(
            br#"
return function(context)
    local shader = context:shader("b.wgsl")
    assert(shader ~= nil, "b.wgsl requires native shader provenance")
    return { draw = function(self, renderer) end }
end
"#,
        );

        let (index_a, index_b) = file.with_file_mut(|inner| {
            // SAFETY: test-owned synthetic RSTB/Luau envelopes.
            unsafe {
                let (index_a, _) = inner
                    .register_shader_with_host_authorization("a.wgsl", &shader_bytes)
                    .expect("register shader a");
                let (index_b, _) = inner
                    .register_shader_with_host_authorization("b.wgsl", &shader_bytes)
                    .expect("register shader b");
                inner
                    .register_script_with_host_authorization("ProbeA", &probe_a_script)
                    .expect("register ProbeA");
                inner
                    .register_script_with_host_authorization("ProbeB", &probe_b_script)
                    .expect("register ProbeB");
                (index_a, index_b)
            }
        });
        let handle_a = file.with_file(|inner| inner.assets()[index_a as usize].clone());
        let handle_b = file.with_file(|inner| inner.assets()[index_b as usize].clone());

        let logs = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let logs_sink = Arc::clone(&logs);
        let log_sink: nux_scripting::vm::ScriptingLogSink = Arc::new(move |_level, line| {
            logs_sink
                .lock()
                .expect("logs")
                .push(String::from_utf8_lossy(line).into_owned());
        });

        // SAFETY: test asserts synthetic provenance for `index_a` only, even
        // though `index_b` carries identical bytes.
        let scripted = unsafe {
            ScriptedFile::attach_to_file_with_trusted_native_shaders(
                file.clone(),
                Arc::new(NoopScriptHostExtension),
                ScriptExecutionLimits::new(),
                None,
                Some(log_sink),
                [(index_a, shader_bytes.as_slice())],
            )
        }
        .expect("attach with trusted native shader");

        assert!(
            probe_shader_lookup(&file, "ProbeA"),
            "pre-authorized index_a must resolve via context:shader('a.wgsl'); logs={:?}",
            logs.lock().expect("logs")
        );
        assert!(
            !probe_shader_lookup(&file, "ProbeB"),
            "sibling index_b sharing identical bytes must not resolve via context:shader('b.wgsl')"
        );

        // Authorizing `index_b` directly (without a separate `sync_shader_asset`)
        // must make a fresh `context:shader('b.wgsl')` lookup succeed immediately.
        // SAFETY: test asserts synthetic provenance for `index_b`.
        unsafe { scripted.authorize_native_shader_asset(index_b, &shader_bytes) };
        assert!(
            probe_shader_lookup(&file, "ProbeB"),
            "authorize_native_shader_asset must refresh catalog entry immediately"
        );

        // Revoking `index_a` directly (without a separate `sync_shader_asset`)
        // must make a fresh `context:shader('a.wgsl')` lookup refuse immediately,
        // while sibling `index_b` continues to resolve.
        scripted.revoke_native_shader_asset(index_a);
        assert!(
            !probe_shader_lookup(&file, "ProbeA"),
            "revoke_native_shader_asset must refresh catalog entry immediately so context:shader('a.wgsl') returns nil"
        );
        assert!(
            probe_shader_lookup(&file, "ProbeB"),
            "revoking index_a must preserve sibling index_b lookup"
        );
        let authorities = scripted.installed.shader_authorities.borrow();
        assert!(!authorities.contains_key(&handle_a));
        assert!(authorities.contains_key(&handle_b));
        assert!(shader_creations.get() >= 3);
    }
}
