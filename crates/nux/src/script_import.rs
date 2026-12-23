//! Authenticated, factory-first host setup around the translated File importer.
//! Script programs and object lifecycle belong to the native File, not this seam.
use crate::ensure;
use crate::error::{Context, Error, Result};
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
    #[allow(dead_code)]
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

    #[allow(dead_code)]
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
    #[allow(dead_code)]
    fn authorizes_native_shader_code(&self) -> bool {
        self.native_shader_code
    }
}

pub use nux_scripting::engine_host::{EngineScriptBackend, EngineScriptHost};

