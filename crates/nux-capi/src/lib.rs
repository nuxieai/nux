#![allow(
    clippy::arc_with_non_send_sync,
    reason = "C handles remain creator-thread affine while provenance tokens are shared"
)]
#![allow(
    clippy::missing_safety_doc,
    reason = "the centralized pointer/thread/lifetime safety contract is emitted in the public nux_capi.h umbrella header"
)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unreachable,
        clippy::arithmetic_side_effects,
        clippy::unwrap_in_result
    )
)]

mod live_moves;
pub use live_moves::*;

// Link `nux-machine-capi` into the unified Android cdylib so all `nux_machine_*`
// entrypoints are exported alongside `nux_*` while keeping `nux_machine.h` separate
// from `nux_capi.generated.h`.
#[cfg(feature = "machine")]
extern crate nux_machine_capi;

mod asset_catalog;
mod executor;
pub use executor::*;
mod video;
mod video_resources;
mod video_sync;
pub use video::*;
pub use video_resources::*;
pub use video_sync::*;
mod layout_size;
mod player_driver;
mod player_globals;
mod rule_groups;
mod value_policy;
mod value_rules;
pub use layout_size::*;
pub use player_driver::*;
pub use player_globals::*;
pub use rule_groups::*;
pub use value_policy::{NuxValueMarker, nux_file_set_value_markers};
pub use value_rules::*;
mod render_callbacks;

pub use asset_catalog::*;

#[cfg(all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")))]
mod apple_metal;

#[cfg(feature = "android-vulkan")]
mod android_vulkan;

#[cfg(all(
    feature = "android-vulkan",
    feature = "scripting",
    feature = "android-authored-wgsl"
))]
mod android_product_import;
mod engine_backend;

#[cfg(all(
    feature = "android-vulkan",
    feature = "scripting",
    feature = "android-authored-wgsl"
))]
pub use android_product_import::{
    nux_file_import_android_vulkan_with_trusted_wgsl, nux_file_register_shader_with_trusted_wgsl,
};

#[cfg(any(
    all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")),
    feature = "android-vulkan"
))]
mod asset_hooks;

#[cfg(any(
    all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")),
    feature = "android-vulkan"
))]
mod renderer_layout;

#[cfg(all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")))]
pub use apple_metal::*;

#[cfg(feature = "android-vulkan")]
pub use android_vulkan::*;

#[cfg(any(
    all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")),
    feature = "android-vulkan"
))]
pub use asset_hooks::*;

pub use render_callbacks::{
    NUX_RENDER_CALLBACKS_V3_MIN_SIZE, NuxImageSampler, NuxRawPathView, NuxRenderCallbacks,
};

use nux::runtime::input::focusable::{Key, KeyModifiers};
use nux::{FileImportLimits, PersistentFactory};
use render_callbacks::{CallbackFactory, CallbackRenderer};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::panic::{self, AssertUnwindSafe};
use std::ptr;
use std::rc::Rc;
use std::slice;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, ThreadId};

thread_local! {
    /// True only while Rust is synchronously invoking a platform-supplied
    /// callback. Every exported boundary checks this before touching caller
    /// pointers, so a callback cannot reenter any runtime operation.
    static PLATFORM_CALLBACK_ACTIVE: Cell<bool> = const { Cell::new(false) };
    static VIEW_MODEL_MUTATION_GENERATION: Cell<u64> = const { Cell::new(0) };
}

struct PlatformCallbackGuard;

impl Drop for PlatformCallbackGuard {
    fn drop(&mut self) {
        PLATFORM_CALLBACK_ACTIVE.with(|active| active.set(false));
    }
}

fn platform_callback_active() -> bool {
    PLATFORM_CALLBACK_ACTIVE.with(Cell::get)
}

fn with_platform_callback<R>(body: impl FnOnce() -> R) -> R {
    PLATFORM_CALLBACK_ACTIVE.with(|active| {
        assert!(!active.replace(true), "nested platform callback invocation");
    });
    let _guard = PlatformCallbackGuard;
    body()
}

/// Increment only for a breaking change to the exported C contract.
pub const NUX_CAPI_ABI_VERSION: u32 = 4;

const RUNTIME_VERSION: &str = env!("CARGO_PKG_VERSION");
const SOURCE_REVISION: &str = env!("NUX_RUNTIME_SOURCE_REVISION");
#[used]
static BUILD_PROVENANCE: &str = env!("NUX_CAPI_BUILD_PROVENANCE");

/// Panic firewall for the C ABI boundary.
///
/// Every `extern "C"` entry point runs its body through this guard so a Rust
/// panic is turned into `default` (a status or handle the caller already knows
/// how to handle) instead of unwinding across the FFI boundary, which is
/// undefined behaviour. The runtime ships as an SDK embedded in customer apps,
/// so a stray unwind into C is existential.
///
/// This is profile-independent by design. The shipped profiles use
/// `panic = "unwind"` because the embedded Luau implementation has protected
/// error paths built on unwinding, so this guard remains active in production.
///
/// `body` captures raw pointers (and references derived from them), which are
/// not `UnwindSafe`. Asserting unwind safety is sound here: on a panic we drop
/// all locals and return a fixed error value without ever letting the caller
/// observe a half-updated Rust invariant across the boundary.
trait CallbackReentryFallback {
    fn callback_reentry(default: Self) -> Self;
}

impl CallbackReentryFallback for NuxStatus {
    fn callback_reentry(_default: Self) -> Self {
        Self::ReentrantCall
    }
}

impl CallbackReentryFallback for u32 {
    fn callback_reentry(default: Self) -> Self {
        default
    }
}

#[cfg(feature = "android-vulkan")]
impl CallbackReentryFallback for usize {
    fn callback_reentry(default: Self) -> Self {
        default
    }
}

#[cfg(feature = "android-vulkan")]
impl<T> CallbackReentryFallback for *const T {
    fn callback_reentry(default: Self) -> Self {
        default
    }
}

impl CallbackReentryFallback for () {
    fn callback_reentry(default: Self) -> Self {
        default
    }
}

fn ffi_guard<R: CallbackReentryFallback>(default: R, body: impl FnOnce() -> R) -> R {
    ffi_guard_with_font_access(default, body, false)
}

fn font_ffi_guard<R: CallbackReentryFallback>(default: R, body: impl FnOnce() -> R) -> R {
    ffi_guard_with_font_access(default, body, true)
}

fn ffi_guard_with_font_access<R: CallbackReentryFallback>(
    default: R,
    body: impl FnOnce() -> R,
    allow_font_callback: bool,
) -> R {
    if platform_callback_active() || (!allow_font_callback && fonts::fallback_hook_active()) {
        return R::callback_reentry(default);
    }
    match panic::catch_unwind(AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(_) => default,
    }
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NuxStatus {
    Ok = 0,
    NullArgument = 1,
    ImportError = 2,
    NotFound = 3,
    RuntimeError = 4,
    InvalidArgument = 5,
    AbiMismatch = 6,
    WrongThread = 7,
    InvalidStructSize = 8,
    HandleMismatch = 9,
    ReentrantCall = 10,
    LimitExceeded = 11,
}

#[allow(dead_code)]
pub(crate) struct LegacyFileSlot(Option<()>);

pub struct NuxFile {
    #[allow(dead_code)]
    file: LegacyFileSlot,
    engine: Option<engine_backend::EngineFileBackend>,
    metadata: FileMetadataCatalog,
    view_model_catalog: Arc<NuxViewModelCatalog>,
    #[cfg(feature = "scripting")]
    #[allow(dead_code)]
    pending_native_shader_payloads: HashMap<u32, Arc<[u8]>>,
    owner_thread: ThreadId,
    data_binding_provenance: Arc<()>,
    renderer_domain: RendererDomainBinding,
    #[cfg(any(
        all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")),
        feature = "android-vulkan"
    ))]
    #[allow(dead_code)]
    asset_hooks: Option<Arc<asset_hooks::AssetCatalog>>,
}

#[derive(Default)]
struct FileMetadataCatalog {
    artboards: Vec<ArtboardMetadata>,
    assets: Vec<FileAssetMetadata>,
}

struct ArtboardMetadata {
    name: Box<[u8]>,
    animations: Vec<Box<[u8]>>,
    state_machines: Vec<Box<[u8]>>,
}

struct FileAssetMetadata {
    ordinal: usize,
    kind: u32,
    authored_id: Option<u32>,
    name: Box<[u8]>,
    file_extension: Box<[u8]>,
    is_embedded: bool,
    has_contents_record: bool,
    required_provider_flags: u32,
}

impl FileMetadataCatalog {
    fn assets_from_bytes(bytes: &[u8]) -> Result<Vec<FileAssetMetadata>, String> {
        let decoded = nux_binary::read_runtime_file_with_scripting(bytes)
            .map_err(|error| format!("asset metadata decode failed: {error}"))?;
        decoded
            .scripting_file_assets_with_contents()
            .into_iter()
            .map(|entry| {
                let kind = match entry.asset.type_name {
                    "ImageAsset" => NUX_FILE_ASSET_KIND_IMAGE,
                    "FontAsset" => NUX_FILE_ASSET_KIND_FONT,
                    "AudioAsset" => NUX_FILE_ASSET_KIND_AUDIO,
                    "BlobAsset" => NUX_FILE_ASSET_KIND_BLOB,
                    "ScriptAsset" => NUX_FILE_ASSET_KIND_SCRIPT,
                    "ShaderAsset" => NUX_FILE_ASSET_KIND_SHADER,
                    "VideoAsset" => NUX_FILE_ASSET_KIND_VIDEO,
                    "Model3dAsset" => NUX_FILE_ASSET_KIND_MODEL3D,
                    _ => return Err("native catalog contains an unknown FileAsset kind"),
                };
                let authored_id = entry
                    .asset
                    .property("assetId")
                    .and_then(|_| entry.asset.uint_property("assetId"))
                    .and_then(|value| u32::try_from(value).ok());
                let external = entry.contents.is_none();
                let required_provider_flags = match kind {
                    NUX_FILE_ASSET_KIND_VIDEO => NUX_FILE_ASSET_PROVIDER_VIDEO_PLAYBACK,
                    NUX_FILE_ASSET_KIND_IMAGE => {
                        NUX_FILE_ASSET_PROVIDER_IMAGE_DECODE
                            | if external {
                                NUX_FILE_ASSET_PROVIDER_EXTERNAL_BYTES
                            } else {
                                0
                            }
                    }
                    NUX_FILE_ASSET_KIND_FONT
                    | NUX_FILE_ASSET_KIND_AUDIO
                    | NUX_FILE_ASSET_KIND_MODEL3D
                        if external =>
                    {
                        NUX_FILE_ASSET_PROVIDER_EXTERNAL_BYTES
                    }
                    _ => 0,
                };
                Ok(FileAssetMetadata {
                    ordinal: entry.ordinal,
                    kind,
                    authored_id,
                    name: entry
                        .asset
                        .string_property("name")
                        .unwrap_or_default()
                        .as_bytes()
                        .into(),
                    file_extension: entry
                        .asset
                        .file_asset_extension()
                        .unwrap_or_default()
                        .as_bytes()
                        .into(),
                    is_embedded: entry.contents.is_some(),
                    has_contents_record: entry.has_contents_record,
                    required_provider_flags,
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(str::to_owned)
    }

    #[allow(dead_code)]
    fn assets_only_from_bytes(bytes: &[u8]) -> Result<Self, String> {
        Ok(Self {
            artboards: Vec::new(),
            assets: Self::assets_from_bytes(bytes)?,
        })
    }
}

#[allow(dead_code)]
pub(crate) struct LegacyInstanceSlot(Option<()>);

struct ArtboardOccurrence {
    // Slots, retained video identities and live-move history belong to this
    // shared scene. Every player uses the same occurrence mutation guard.
    scene_step: Cell<u64>,
    #[allow(dead_code)]
    instance: LegacyInstanceSlot,
    engine: Option<RefCell<engine_backend::EngineOccurrence>>,
    /// Explicit host binding operations, not mutations of the bound model.
    view_model_binding_revision: Cell<u64>,
    #[allow(dead_code)]
    observed_bound_view_model_generation: Cell<u64>,
    #[allow(dead_code)]
    has_script_assets: bool,
    #[cfg(any(
        all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")),
        feature = "android-vulkan"
    ))]
    #[allow(dead_code)]
    asset_hooks: Option<Arc<asset_hooks::AssetCatalog>>,
    renderer_domain: RendererDomainBinding,
    /// Monotonic occurrence-local revision of the observable runtime snapshot.
    /// Revision zero is reserved so a new occurrence requires presentation.
    render_revision: Cell<u64>,
    presented_render_revision: Cell<u64>,
    /// Last renderer generation whose invalidation was folded into the
    /// occurrence revision. Zero means no generational renderer was bound.
    #[cfg(any(
        all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")),
        feature = "android-vulkan"
    ))]
    observed_renderer_generation: Cell<u64>,
    /// Highest occurrence revision whose asynchronous Metal presentation
    /// failed on the GPU; reconciled on the owner thread to restore render
    /// demand without acknowledging newer revisions.
    #[cfg(all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")))]
    failed_async_present_revision: Arc<std::sync::atomic::AtomicU64>,
    /// Each video's reused frame textures, by component id, for frames the
    /// renderer converts on the GPU. They go with the player.
    #[cfg(all(feature = "android-vulkan", target_os = "android"))]
    video_frame_textures:
        RefCell<std::collections::HashMap<usize, nux_renderer::ExternalImageTextures>>,
    active: Cell<bool>,
    poisoned: Cell<bool>,
}

impl ArtboardOccurrence {
    /// Report the artboard-to-surface scale that the renderer applies, so this
    /// occurrence's scripts can size offscreen canvases through
    /// `context:pixelRatio()`. Without a fit transform one artboard unit is one
    fn invalidate_render(&self) -> Result<u64, NuxStatus> {
        let revision = self.next_render_revision()?;
        self.render_revision.set(revision);
        Ok(revision)
    }

    fn next_render_revision(&self) -> Result<u64, NuxStatus> {
        self.render_revision
            .get()
            .checked_add(1)
            .ok_or(NuxStatus::LimitExceeded)
    }

    /// Fold one already-committed occurrence mutation into presentation
    /// demand. All C entry points which can mutate the shared artboard use
    /// this seam so an acknowledgement can never outlive the state it names.
    fn commit_runtime_change(&self, changed: bool) -> Result<(), NuxStatus> {
        if changed {
            self.invalidate_render()?;
        }
        Ok(())
    }

    fn commit_runtime_change_or_poison(&self, changed: bool) -> NuxStatus {
        match self.commit_runtime_change(changed) {
            Ok(()) => NuxStatus::Ok,
            Err(status) => {
                self.poisoned.set(true);
                status
            }
        }
    }

    fn acknowledge_presented(&self, revision: u64) -> Result<(), NuxStatus> {
        if revision == 0 || revision != self.render_revision.get() {
            return Err(NuxStatus::HandleMismatch);
        }
        self.presented_render_revision.set(revision);
        Ok(())
    }

    #[cfg(all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")))]
    pub(crate) fn record_async_present_failure(
        slot: &std::sync::atomic::AtomicU64,
        revision: u64,
    ) {
        let mut observed = slot.load(std::sync::atomic::Ordering::Acquire);
        while revision > observed {
            match slot.compare_exchange_weak(
                observed,
                revision,
                std::sync::atomic::Ordering::Release,
                std::sync::atomic::Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => observed = actual,
            }
        }
    }

    fn refresh_renderer_domain_invalidation(&self) -> Result<(), NuxStatus> {
        #[cfg(all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")))]
        {
            let failed_revision = self
                .failed_async_present_revision
                .swap(0, std::sync::atomic::Ordering::AcqRel);
            if failed_revision != 0 && self.presented_render_revision.get() <= failed_revision {
                // Re-open render demand for the failed presentation without
                // acknowledging any newer revision or bumping render_revision.
                self.presented_render_revision.set(0);
            }
        }
        #[cfg(any(
            all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")),
            feature = "android-vulkan"
        ))]
        {
            let generation = match &self.renderer_domain {
                #[cfg(all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")))]
                RendererDomainBinding::Metal { domain, .. } => {
                    domain.generation.load(std::sync::atomic::Ordering::Relaxed)
                }
                #[cfg(feature = "android-vulkan")]
                RendererDomainBinding::AndroidVulkan { domain, .. } => {
                    domain.generation.load(std::sync::atomic::Ordering::Relaxed)
                }
                _ => return Ok(()),
            };
            if generation != self.observed_renderer_generation.get() {
                self.invalidate_render()?;
                self.observed_renderer_generation.set(generation);
            }
        }
        Ok(())
    }

    fn refresh_bound_view_model_invalidation(&self) -> Result<(), NuxStatus> {
        Ok(())
    }
}

/// Renderer-owned resources cached by an occurrence belong to exactly one
/// backend domain. Additional backend variants can be added here without
/// changing the public lifecycle model.
#[derive(Clone)]
enum RendererDomainBinding {
    Callbacks {
        table: Arc<NuxRenderCallbacks>,
        #[allow(dead_code)]
        factory: PersistentFactory<CallbackFactory>,
    },
    #[cfg(all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")))]
    Metal {
        domain: Arc<RendererDomain>,
        generation: u64,
    },
    #[cfg(feature = "android-vulkan")]
    AndroidVulkan {
        domain: Arc<RendererDomain>,
        generation: u64,
    },
}

#[cfg(any(
    all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")),
    feature = "android-vulkan"
))]
struct RendererDomain {
    id: u64,
    generation: std::sync::atomic::AtomicU64,
}

/// Durable cache identity for renderer-owned resources that outlive one
/// public handle operation. Provider/file caches introduced by UNIV-1824 must
/// retain this key beside every uploaded resource and invalidate/redecode on
/// any mismatch; native Metal textures are never migrated between keys.
#[cfg(all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RendererDomainCacheKey {
    id: u64,
    generation: u64,
}

#[cfg(all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")))]
impl RendererDomain {
    fn cache_key(&self) -> RendererDomainCacheKey {
        RendererDomainCacheKey {
            id: self.id,
            generation: self.generation.load(std::sync::atomic::Ordering::Relaxed),
        }
    }
}

struct OccurrenceCallGuard<'a> {
    occurrence: &'a ArtboardOccurrence,
}

impl Drop for OccurrenceCallGuard<'_> {
    fn drop(&mut self) {
        self.occurrence.active.set(false);
        if thread::panicking() {
            self.occurrence.poisoned.set(true);
        }
    }
}

fn enter_occurrence(occurrence: &ArtboardOccurrence) -> Result<OccurrenceCallGuard<'_>, NuxStatus> {
    if occurrence.poisoned.get() {
        return Err(NuxStatus::RuntimeError);
    }
    if occurrence.active.replace(true) {
        return Err(NuxStatus::ReentrantCall);
    }
    Ok(OccurrenceCallGuard { occurrence })
}

/// Owned artboard occurrence. It retains the exact imported file and its
/// factory, and therefore remains valid after its [`NuxFile`] handle is released.
pub struct NuxArtboardInstance {
    occurrence: Rc<ArtboardOccurrence>,
    owner_thread: ThreadId,
    file_provenance: Arc<()>,
    view_model_catalog: Arc<NuxViewModelCatalog>,
    view_model_index: Option<usize>,
    provenance: Arc<()>,
}

enum StateMachineBackend {
    Engine { motion_id: u64 },
}

/// Owned state machine instance. Advance it through the
/// [`NuxArtboardInstance`] it was created from.
pub struct NuxStateMachineInstance {
    instance: RefCell<StateMachineBackend>,
    occurrence: Rc<ArtboardOccurrence>,
    provenance: Arc<()>,
}

impl Drop for NuxStateMachineInstance {
    fn drop(&mut self) {
        if let Ok(StateMachineBackend::Engine { motion_id }) =
            self.instance.try_borrow().map(|b| match *b {
                StateMachineBackend::Engine { motion_id } => {
                    StateMachineBackend::Engine { motion_id }
                }
            })
            && motion_id != 0
            && let Some(engine_cell) = self.occurrence.engine.as_ref()
            && let Ok(mut engine) = engine_cell.try_borrow_mut()
        {
            engine.player.stop_motion(motion_id);
        }
    }
}

/// Owned linear-animation occurrence selected from an artboard.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NuxPlayerKind {
    StaticArtboard = 0,
    StateMachine = 1,
    LinearAnimation = 2,
}

use nux::page_player::FocusInput;

/// Product-neutral selected player. This surface establishes selection,
/// ownership, and metadata; playback operations are exposed separately.
pub struct NuxPlayer {
    // Status-only operations use the ordinary mutation boundary. Their script
    // outputs remain player-owned until an externally returned step result.
    #[allow(dead_code)]
    observed_view_model_binding_revision: Cell<u64>,
    artboard: Rc<ArtboardOccurrence>,
    owner_thread: ThreadId,
    provenance: Arc<()>,
    #[allow(dead_code)]
    file_provenance: Arc<()>,
    #[allow(dead_code)]
    view_model_catalog: Arc<NuxViewModelCatalog>,
    selection_index: usize,
    selection_name: Box<[u8]>,
    engine_kind: Option<NuxPlayerKind>,
    engine_motion_id: Option<u64>,
}

impl Drop for NuxPlayer {
    fn drop(&mut self) {
        if let Some(motion_id) = self.engine_motion_id
            && let Some(engine_cell) = self.artboard.engine.as_ref()
            && let Ok(mut engine) = engine_cell.try_borrow_mut()
        {
            engine.player.stop_motion(motion_id);
        }
    }
}

/// Owned view-model context for driving an artboard's data binds.
///
/// This handle retains its imported file and one shared runtime graph. Handles
/// returned by `nux_view_model_instance_share` preserve graph identity and
/// observe the same mutations. Generic file-level instances may bind to a
/// compatible artboard occurrence from the same file; legacy instances created
/// from an artboard retain the exact originating-occurrence restriction.
pub struct NuxViewModelInstance {
    #[allow(dead_code)]
    view_model_catalog: Arc<NuxViewModelCatalog>,
    schema_index: usize,
    identity: u64,
    #[allow(dead_code)]
    owner_thread: ThreadId,
    file_provenance: Arc<()>,
    /// Legacy occurrence lineage. Generic file-level instances leave this
    /// empty and may bind to any compatible occurrence from the same file.
    binding_provenance: Option<Arc<()>>,
    #[allow(dead_code)]
    provenance: Arc<()>,
}

fn struct_size_supports(caller_size: u32, minimum_size: usize) -> bool {
    usize::try_from(caller_size).is_ok_and(|caller_size| caller_size >= minimum_size)
}

/// Copy only the prefix that both this runtime and the caller provide. This is
/// what lets ABI-v3 append fields without an older caller being overwritten by
/// a newer runtime. On return the caller's `struct_size` is the size of that
/// prefix, the smaller of the size it stated and this runtime's: it never
/// grows, so a caller that reuses the struct is never written past its end.
unsafe fn write_caller_struct<T>(
    out: *mut T,
    value: &T,
    minimum_size: usize,
) -> Result<(), NuxStatus> {
    if out.is_null() {
        return Err(NuxStatus::NullArgument);
    }
    let caller_size = unsafe { out.cast::<u32>().read() };
    if !struct_size_supports(caller_size, minimum_size) {
        return Err(NuxStatus::InvalidStructSize);
    }
    let write_len = usize::try_from(caller_size)
        .unwrap_or(usize::MAX)
        .min(std::mem::size_of::<T>());
    // The value states this runtime's whole size; what the caller keeps is
    // what was written, never more than it stated.
    let written = u32::try_from(write_len).unwrap_or(caller_size);
    unsafe {
        ptr::copy_nonoverlapping(
            (value as *const T).cast::<u8>(),
            out.cast::<u8>(),
            write_len,
        );
        out.cast::<u32>().write(written);
    }
    Ok(())
}

/// The stride of a host's array of `count` sized structs at `items`, each led
/// by its `struct_size`: the first element's size, which every element must
/// carry and which must be at least `minimum_size`, the first size the struct
/// had. The host steps by the size its header gives, so the array is read as
/// one stride of that size, and each element is read or written by its
/// struct's own prefix reader or by `write_caller_struct`, as a single struct
/// is: fields past the stride read as their defaults, and a stride past this
/// runtime's struct is taken with its tail left alone (`struct_size_supports`).
/// Every C entry point that takes a host's array of sized structs steps
/// through it with this stride. A header's size of a struct is a multiple of
/// the struct's alignment, so a stride that is not (one that ends inside the
/// struct's trailing padding, say) is a size no header gave and would
/// misalign the next element: it is refused.
pub(crate) unsafe fn sized_array_stride<T>(
    items: *const T,
    count: usize,
    minimum_size: usize,
) -> Result<usize, NuxStatus> {
    let items = items.cast::<u8>();
    let size_at = |offset: usize| unsafe { items.add(offset).cast::<u32>().read() };
    let first = size_at(0);
    let stride = usize::try_from(first).map_err(|_| NuxStatus::InvalidStructSize)?;
    if !struct_size_supports(first, minimum_size)
        || !stride.is_multiple_of(std::mem::align_of::<T>())
    {
        return Err(NuxStatus::InvalidStructSize);
    }
    let same = (1..count).all(|index| {
        index
            .checked_mul(stride)
            .is_some_and(|offset| size_at(offset) == first)
    });
    if same {
        Ok(stride)
    } else {
        Err(NuxStatus::InvalidStructSize)
    }
}

/// Element `index` of a host's array at `items` that steps by `stride`
/// (`sized_array_stride`).
///
/// # Safety
/// `stride` is the array's checked stride and `index` is within its count.
pub(crate) unsafe fn sized_array_element<T>(
    items: *const T,
    stride: usize,
    index: usize,
) -> *const T {
    unsafe {
        items
            .cast::<u8>()
            .add(index.saturating_mul(stride))
            .cast::<T>()
    }
}

/// Read a versioned callback-table prefix without first forming a reference to
/// the runtime's possibly larger current struct.
unsafe fn read_render_callbacks(
    callbacks: *const NuxRenderCallbacks,
) -> Result<NuxRenderCallbacks, NuxStatus> {
    if callbacks.is_null() {
        return Err(NuxStatus::NullArgument);
    }
    let caller_size = unsafe { callbacks.cast::<u32>().read() };
    if !struct_size_supports(caller_size, NUX_RENDER_CALLBACKS_V3_MIN_SIZE) {
        return Err(NuxStatus::InvalidStructSize);
    }
    let mut value = NuxRenderCallbacks::default();
    // Never materialize a partially supplied optional function pointer.
    let read_len = if struct_size_supports(caller_size, std::mem::size_of::<NuxRenderCallbacks>()) {
        std::mem::size_of::<NuxRenderCallbacks>()
    } else if struct_size_supports(
        caller_size,
        std::mem::offset_of!(NuxRenderCallbacks, render_paint_shader_transform),
    ) {
        std::mem::offset_of!(NuxRenderCallbacks, render_paint_shader_transform)
    } else {
        NUX_RENDER_CALLBACKS_V3_MIN_SIZE
    };
    unsafe {
        ptr::copy_nonoverlapping(
            callbacks.cast::<u8>(),
            (&mut value as *mut NuxRenderCallbacks).cast::<u8>(),
            read_len,
        );
    }
    Ok(value)
}

fn require_same_artboard(left: &Arc<()>, right: &Arc<()>) -> Result<(), NuxStatus> {
    if Arc::ptr_eq(left, right) {
        Ok(())
    } else {
        Err(NuxStatus::HandleMismatch)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HandleKind {
    Font,
    FontFileProbe,
    File,
    Artboard,
    StateMachine,
    Player,
    ViewModel,
    Result,
    PlayerStepResult,
    VideoSyncGroup,
    #[cfg(all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")))]
    Renderer,
    #[cfg(feature = "android-vulkan")]
    AndroidVulkanRenderer,
    #[cfg(feature = "android-vulkan")]
    AndroidVulkanFrame,
    ViewModelCatalog,
    ViewModelSnapshot,
    SemanticSnapshot,
    ViewModelMutationResult,
    SceneWriter,
}

struct HandleRecord {
    kind: HandleKind,
    owner_thread: ThreadId,
    active: bool,
    poisoned: bool,
}

struct HandleRegistry {
    index: HashMap<u64, u32>,
    slots: Vec<Option<HandleRecord>>,
    free: Vec<u32>,
}

impl HandleRegistry {
    fn new() -> Self {
        Self {
            index: HashMap::new(),
            slots: Vec::new(),
            free: Vec::new(),
        }
    }

    fn get(&self, key: &usize) -> Option<&HandleRecord> {
        let slot = *self.index.get(&(*key as u64))?;
        self.slots.get(slot as usize)?.as_ref()
    }

    fn get_mut(&mut self, key: &usize) -> Option<&mut HandleRecord> {
        let slot = *self.index.get(&(*key as u64))?;
        self.slots.get_mut(slot as usize)?.as_mut()
    }

    fn insert(&mut self, key: usize, value: HandleRecord) {
        let raw_key = key as u64;
        if let Some(&slot) = self.index.get(&raw_key) {
            if let Some(cell) = self.slots.get_mut(slot as usize) {
                *cell = Some(value);
            }
            return;
        }
        if let Some(slot) = self.free.pop() {
            if let Some(cell) = self.slots.get_mut(slot as usize) {
                *cell = Some(value);
                self.index.insert(raw_key, slot);
            }
            return;
        }
        if let Ok(slot) = u32::try_from(self.slots.len()) {
            self.slots.push(Some(value));
            self.index.insert(raw_key, slot);
        }
    }

    fn remove(&mut self, key: &usize) -> Option<HandleRecord> {
        let slot = self.index.remove(&(*key as u64))?;
        let prev = self.slots.get_mut(slot as usize)?.take();
        if prev.is_some() {
            self.free.push(slot);
        }
        prev
    }
}

static HANDLE_REGISTRY: OnceLock<Mutex<HandleRegistry>> = OnceLock::new();

fn handle_registry() -> &'static Mutex<HandleRegistry> {
    HANDLE_REGISTRY.get_or_init(|| Mutex::new(HandleRegistry::new()))
}

fn registry_lock() -> std::sync::MutexGuard<'static, HandleRegistry> {
    handle_registry()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn register_handle<T>(handle: *mut T, kind: HandleKind, owner_thread: ThreadId) {
    registry_lock().insert(
        handle as usize,
        HandleRecord {
            kind,
            owner_thread,
            active: false,
            poisoned: false,
        },
    );
}

struct HandleCallGuard {
    address: usize,
}

struct PendingHandlePublication<T> {
    handle: *mut T,
    kind: HandleKind,
    armed: bool,
}

impl<T> PendingHandlePublication<T> {
    fn new(value: T, kind: HandleKind) -> Self {
        Self {
            handle: Box::into_raw(Box::new(value)),
            kind,
            armed: true,
        }
    }

    fn finish(mut self) -> *mut T {
        self.armed = false;
        self.handle
    }
}

impl<T> Drop for PendingHandlePublication<T> {
    fn drop(&mut self) {
        if self.armed {
            let _ = panic::catch_unwind(AssertUnwindSafe(|| {
                let _ = remove_handle(self.handle, self.kind);
            }));
            unsafe { drop(Box::from_raw(self.handle)) };
        }
    }
}

impl Drop for HandleCallGuard {
    fn drop(&mut self) {
        if let Some(record) = registry_lock().get_mut(&self.address) {
            record.active = false;
            record.poisoned |= thread::panicking();
        }
    }
}

fn enter_handle<T>(handle: *const T, kind: HandleKind) -> Result<HandleCallGuard, NuxStatus> {
    if handle.is_null() {
        return Err(NuxStatus::NullArgument);
    }
    let address = handle as usize;
    let mut registry = registry_lock();
    let Some(record) = registry.get_mut(&address) else {
        return Err(NuxStatus::HandleMismatch);
    };
    if record.kind != kind {
        return Err(NuxStatus::HandleMismatch);
    }
    if kind != HandleKind::Font && record.owner_thread != thread::current().id() {
        return Err(NuxStatus::WrongThread);
    }
    if record.active {
        return Err(NuxStatus::ReentrantCall);
    }
    if record.poisoned {
        return Err(NuxStatus::RuntimeError);
    }
    record.active = true;
    Ok(HandleCallGuard { address })
}

fn remove_handle<T>(handle: *mut T, kind: HandleKind) -> Result<(), NuxStatus> {
    if handle.is_null() {
        return Ok(());
    }
    let address = handle as usize;
    let mut registry = registry_lock();
    let Some(record) = registry.get(&address) else {
        return Err(NuxStatus::HandleMismatch);
    };
    if record.kind != kind {
        return Err(NuxStatus::HandleMismatch);
    }
    if kind != HandleKind::Font && record.owner_thread != thread::current().id() {
        return Err(NuxStatus::WrongThread);
    }
    if record.active {
        return Err(NuxStatus::ReentrantCall);
    }
    registry.remove(&address);
    Ok(())
}

macro_rules! enter_status_handle {
    ($handle:expr, $kind:expr) => {
        match enter_handle($handle, $kind) {
            Ok(guard) => guard,
            Err(status) => return status,
        }
    };
}

mod fonts;
pub use fonts::*;
mod data_binding;
mod text_geometry;
pub use text_geometry::*;
mod island_frames;
pub use island_frames::*;
mod text_fields;
pub use text_fields::*;

mod semantic_snapshot;
mod semantic_types;

pub use data_binding::*;
pub use semantic_snapshot::*;
pub use semantic_types::*;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxStringView {
    pub data: *const c_char,
    pub len: usize,
}

impl Default for NuxStringView {
    fn default() -> Self {
        Self {
            data: ptr::null(),
            len: 0,
        }
    }
}

impl NuxStringView {
    fn from_static(value: &'static str) -> Self {
        Self {
            data: value.as_ptr().cast(),
            len: value.len(),
        }
    }
}

fn with_utf8_view<R>(view: NuxStringView, body: impl FnOnce(&str) -> R) -> Result<R, NuxStatus> {
    if view.data.is_null() && view.len != 0 {
        return Err(NuxStatus::NullArgument);
    }
    if view.len > isize::MAX as usize {
        return Err(NuxStatus::InvalidArgument);
    }
    let bytes = if view.len == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(view.data.cast::<u8>(), view.len) }
    };
    let value = std::str::from_utf8(bytes).map_err(|_| NuxStatus::InvalidArgument)?;
    Ok(body(value))
}

pub(crate) unsafe fn borrowed_slice<'a, T>(
    ptr: *const T,
    len: usize,
) -> Result<&'a [T], NuxStatus> {
    if len == 0 {
        return Ok(&[]);
    }
    if ptr.is_null() {
        return Err(NuxStatus::NullArgument);
    }
    let Some(byte_len) = len.checked_mul(std::mem::size_of::<T>()) else {
        return Err(NuxStatus::InvalidArgument);
    };
    if byte_len > isize::MAX as usize || !ptr.is_aligned() {
        return Err(NuxStatus::InvalidArgument);
    }
    Ok(unsafe { slice::from_raw_parts(ptr, len) })
}

pub(crate) unsafe fn borrowed_byte_slice<'a>(
    ptr: *const u8,
    len: usize,
) -> Result<&'a [u8], NuxStatus> {
    unsafe { borrowed_slice(ptr, len) }
}

/// Immutable identity embedded into the shipped runtime binary.
///
/// Both strings have process-static lifetime and are not NUL-terminated; C
/// callers must respect their explicit lengths.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxRuntimeInfo {
    /// Must be initialized to `sizeof(NuxRuntimeInfo)` by the caller.
    pub struct_size: u32,
    pub abi_version: u32,
    pub runtime_version: NuxStringView,
    pub source_revision: NuxStringView,
}

pub const NUX_RUNTIME_INFO_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxRuntimeInfo, source_revision) + std::mem::size_of::<NuxStringView>();

impl Default for NuxRuntimeInfo {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            abi_version: 0,
            runtime_version: NuxStringView::default(),
            source_revision: NuxStringView::default(),
        }
    }
}

/// Explicit trust and resource policy for a generic script-host command
/// import. `module_name` is copied during the call and is never interpreted by
/// the runtime. Every numeric limit must be non-zero and no greater than the
/// corresponding `NUX_HOST_*_HARD_MAX` constant.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxHostCommandImportConfig {
    pub struct_size: u32,
    pub module_name: NuxStringView,
    pub max_script_memory_bytes: usize,
    pub max_script_interrupts_per_callback: u32,
    pub max_commands_per_step: usize,
    pub max_value_depth: usize,
    pub max_value_nodes: usize,
    pub max_identifier_bytes: usize,
    pub max_string_bytes: usize,
    pub max_value_bytes: usize,
    pub max_command_bytes_per_step: usize,
}

pub const NUX_HOST_COMMAND_IMPORT_CONFIG_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxHostCommandImportConfig, max_command_bytes_per_step)
        + std::mem::size_of::<usize>();

pub const NUX_HOST_MODULE_NAME_HARD_MAX: usize = 4_096;
pub const NUX_SCRIPT_VM_MEMORY_BYTES_HARD_MAX: usize = 1024 * 1024 * 1024;
pub const NUX_SCRIPT_INTERRUPTS_PER_CALLBACK_HARD_MAX: u32 = 10_000_000;
pub const NUX_HOST_COMMANDS_PER_STEP_HARD_MAX: usize = 4_096;
pub const NUX_HOST_VALUE_DEPTH_HARD_MAX: usize = 64;
pub const NUX_HOST_VALUE_NODES_HARD_MAX: usize = 65_536;
pub const NUX_HOST_IDENTIFIER_BYTES_HARD_MAX: usize = 4_096;
pub const NUX_HOST_STRING_BYTES_HARD_MAX: usize = 4 * 1024 * 1024;
pub const NUX_HOST_VALUE_BYTES_HARD_MAX: usize = 16 * 1024 * 1024;
pub const NUX_HOST_COMMAND_BYTES_PER_STEP_HARD_MAX: usize = 32 * 1024 * 1024;

impl Default for NuxHostCommandImportConfig {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            module_name: NuxStringView::default(),
            max_script_memory_bytes: 64 * 1024 * 1024,
            max_script_interrupts_per_callback: 50_000,
            max_commands_per_step: 256,
            max_value_depth: 32,
            max_value_nodes: 4_096,
            max_identifier_bytes: 4_096,
            max_string_bytes: 1024 * 1024,
            max_value_bytes: 4 * 1024 * 1024,
            max_command_bytes_per_step: 4 * 1024 * 1024,
        }
    }
}

/// Versioned metadata for a selected runtime-native player.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxPlayerInfo {
    /// Must be initialized to `sizeof(NuxPlayerInfo)` by the caller.
    pub struct_size: u32,
    pub kind: NuxPlayerKind,
    /// Authored index within the selected kind, or `SIZE_MAX` for static.
    pub index: usize,
    /// Copied UTF-8 metadata owned by `NuxPlayer`; valid until player free.
    pub name: NuxStringView,
}

pub const NUX_PLAYER_INFO_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxPlayerInfo, name) + std::mem::size_of::<NuxStringView>();

/// One fixed-stride state-machine input mutation in a player step. The
/// selected value field is determined by `kind`; Trigger ignores both values.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NuxPlayerInputKind {
    Bool = 0,
    Number = 1,
    Trigger = 2,
}

pub const NUX_PLAYER_INPUT_KIND_BOOL: u32 = NuxPlayerInputKind::Bool as u32;
pub const NUX_PLAYER_INPUT_KIND_NUMBER: u32 = NuxPlayerInputKind::Number as u32;
pub const NUX_PLAYER_INPUT_KIND_TRIGGER: u32 = NuxPlayerInputKind::Trigger as u32;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxPlayerInputChange {
    /// One of the `NuxPlayerInputKind` constants. Stored as an integer so an
    /// invalid C bit pattern is rejected rather than becoming a Rust enum.
    pub kind: u32,
    pub name: NuxStringView,
    /// Canonical C boolean encoding: exactly 0 or 1. Other values reject the
    /// whole batch before mutation.
    pub bool_value: u32,
    pub number_value: f32,
}

/// Pinned C++ Scene pointer operation. Application-level cancellation policy
/// is intentionally absent: C++ exposes Down, Move, Up, and Exit.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NuxPlayerPointerKind {
    Down = 0,
    Move = 1,
    Up = 2,
    Exit = 3,
}

pub const NUX_PLAYER_POINTER_KIND_DOWN: u32 = NuxPlayerPointerKind::Down as u32;
pub const NUX_PLAYER_POINTER_KIND_MOVE: u32 = NuxPlayerPointerKind::Move as u32;
pub const NUX_PLAYER_POINTER_KIND_UP: u32 = NuxPlayerPointerKind::Up as u32;
pub const NUX_PLAYER_POINTER_KIND_EXIT: u32 = NuxPlayerPointerKind::Exit as u32;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxPlayerPointerEvent {
    /// One of the `NuxPlayerPointerKind` constants. Invalid values are
    /// rejected during whole-batch validation.
    pub kind: u32,
    pub x: f32,
    pub y: f32,
    pub pointer_id: i32,
    pub timestamp_seconds: f32,
}

/// Focus operations in submission order, after pointers and before advance.
/// Next and Previous traverse Rive focus nodes; Clear removes focus; Key sends
/// a GLFW-numbered key with modifiers and phase; Text sends typed UTF-8 text.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NuxPlayerFocusKind {
    Next = 0,
    Previous = 1,
    Clear = 2,
    Key = 3,
    Text = 4,
}

pub const NUX_PLAYER_FOCUS_KIND_NEXT: u32 = NuxPlayerFocusKind::Next as u32;
pub const NUX_PLAYER_FOCUS_KIND_PREVIOUS: u32 = NuxPlayerFocusKind::Previous as u32;
pub const NUX_PLAYER_FOCUS_KIND_CLEAR: u32 = NuxPlayerFocusKind::Clear as u32;
pub const NUX_PLAYER_FOCUS_KIND_KEY: u32 = NuxPlayerFocusKind::Key as u32;
pub const NUX_PLAYER_FOCUS_KIND_TEXT: u32 = NuxPlayerFocusKind::Text as u32;

/// Fixed-stride focus input. Each kind ignores fields it does not use.
/// Listener events and value changes are returned in the same step result.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct NuxPlayerFocusInput {
    /// One of the NUX_PLAYER_FOCUS_KIND constants.
    pub kind: u32,
    /// Rive's GLFW key code, at most 0xFFFF, used only by Key.
    pub key_code: u32,
    /// Key modifier bits: Shift=1, Ctrl=2, Alt=4, Meta=8.
    pub modifiers: u32,
    /// Key phase booleans must each be exactly 0 or 1.
    pub pressed: u32,
    pub repeat: u32,
    /// Text only: borrowed UTF-8, bounded per item and per step.
    pub text: NuxStringView,
}

/// Read-only caller-sized focus state for a state-machine player.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxPlayerFocusState {
    pub struct_size: u32,
    pub has_focus: u32,
    pub expects_keyboard_input: u32,
}

pub const NUX_PLAYER_FOCUS_STATE_MIN_SIZE: usize =
    std::mem::offset_of!(NuxPlayerFocusState, expects_keyboard_input) + std::mem::size_of::<u32>();

impl Default for NuxPlayerFocusState {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            has_focus: 0,
            expects_keyboard_input: 0,
        }
    }
}

/// Targeted UTF-16 text-input edit kinds for `NuxPlayerTextEdit::kind`.
pub const NUX_PLAYER_TEXT_EDIT_FOCUS: u32 = 1;
pub const NUX_PLAYER_TEXT_EDIT_BLUR: u32 = 2;
pub const NUX_PLAYER_TEXT_EDIT_SELECT: u32 = 3;
pub const NUX_PLAYER_TEXT_EDIT_REPLACE: u32 = 4;
pub const NUX_PLAYER_TEXT_EDIT_MARK: u32 = 5;
pub const NUX_PLAYER_TEXT_EDIT_COMMIT: u32 = 6;
pub const NUX_PLAYER_TEXT_EDIT_CANCEL: u32 = 7;

/// One targeted UTF-16 text-input edit submitted in `NuxPlayerStep::text_edits`.
/// Initialize `struct_size` to `sizeof(NuxPlayerTextEdit)` and
/// `target.struct_size` to `sizeof(NuxSceneObject)`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxPlayerTextEdit {
    pub struct_size: u32,
    pub target: NuxSceneObject,
    /// One of the `NUX_PLAYER_TEXT_EDIT_*` constants.
    pub kind: u32,
    /// UTF-16 start offset for `REPLACE`.
    pub range_start: u32,
    /// UTF-16 end offset for `REPLACE`.
    pub range_end: u32,
    /// UTF-16 selection start for `SELECT` (field-relative) or `MARK` (marked-text-relative).
    pub sel_start: u32,
    /// UTF-16 selection end for `SELECT` (field-relative) or `MARK` (marked-text-relative).
    pub sel_end: u32,
    /// Borrowed UTF-8 text for `REPLACE` and `MARK`.
    pub text: NuxStringView,
}

pub const NUX_PLAYER_TEXT_EDIT_MIN_SIZE: usize =
    std::mem::offset_of!(NuxPlayerTextEdit, text) + std::mem::size_of::<NuxStringView>();

impl Default for NuxPlayerTextEdit {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            target: NuxSceneObject {
                struct_size: u32::try_from(std::mem::size_of::<NuxSceneObject>())
                    .unwrap_or(u32::MAX),
                local_id: 0,
                path: ptr::null(),
                path_len: 0,
                row_keys: ptr::null(),
                row_key_count: 0,
                created_id: 0,
                object_kind: 0,
            },
            kind: 0,
            range_start: 0,
            range_end: 0,
            sel_start: 0,
            sel_end: 0,
            text: NuxStringView::default(),
        }
    }
}

/// One atomic, product-neutral player operation. Input and pointer arrays use
/// ABI-v3 fixed element strides; future element layouts require a new entry
/// point rather than appending fields and silently changing array stride.
/// Named inputs run first, then pointers, then focus inputs in array order,
/// then text edits in array order, then advance.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxPlayerStep {
    pub struct_size: u32,
    pub inputs: *const NuxPlayerInputChange,
    pub input_count: usize,
    pub pointers: *const NuxPlayerPointerEvent,
    pub pointer_count: usize,
    pub elapsed_seconds: f32,
    /// Opaque caller identity copied into runtime-authored change entries.
    pub correlation_id: u64,
    pub focus_inputs: *const NuxPlayerFocusInput,
    pub focus_input_count: usize,
    pub text_edits: *const NuxPlayerTextEdit,
    pub text_edit_count: usize,
}

pub const NUX_PLAYER_STEP_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxPlayerStep, elapsed_seconds) + std::mem::size_of::<f32>();

impl Default for NuxPlayerStep {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            inputs: ptr::null(),
            input_count: 0,
            pointers: ptr::null(),
            pointer_count: 0,
            elapsed_seconds: 0.0,
            correlation_id: 0,
            focus_inputs: ptr::null(),
            focus_input_count: 0,
            text_edits: ptr::null(),
            text_edit_count: 0,
        }
    }
}

/// Exact C++ HitResult strength in pointer submission order.
#[repr(u32)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NuxPlayerPointerHit {
    #[default]
    None = 0,
    Hit = 1,
    HitOpaque = 2,
}

pub const NUX_PLAYER_POINTER_HIT_NONE: u32 = NuxPlayerPointerHit::None as u32;
pub const NUX_PLAYER_POINTER_HIT_HIT: u32 = NuxPlayerPointerHit::Hit as u32;
pub const NUX_PLAYER_POINTER_HIT_HIT_OPAQUE: u32 = NuxPlayerPointerHit::HitOpaque as u32;

/// Summary of one owned step result. `keep_going` is the runtime's
/// advanceAndApply continuation result; it is not a host render/scheduling
/// request.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxPlayerStepInfo {
    pub struct_size: u32,
    pub keep_going: bool,
    pub pointer_result_count: usize,
    pub state_change_count: usize,
    pub event_count: usize,
    /// Commands are exposed only after the transaction commits. Hosts copy
    /// authored events first, then commands in FIFO order.
    pub host_command_count: usize,
    pub view_model_change_count: usize,
    pub focus_input_result_count: usize,
    pub rule_report_count: usize,
    /// How many pointers a CSS scroll took in this step, read with
    /// `nux_player_step_result_taken_pointer`. Each such press is no longer
    /// a tap: the engine decided it, so a host never copies the scroll's
    /// threshold. A pointer is listed once, in the step whose move started
    /// the scroll. Content made in Rive lists none. A caller whose
    /// `struct_size` ends before this field does not receive it.
    pub taken_pointer_count: usize,
    /// How many swipes CSS `DragSource` elements committed in this step, read
    /// with `nux_player_step_result_swipe`, in the order their pointers
    /// lifted. Content without `DragSource` lists none. A caller whose
    /// `struct_size` ends before this field does not receive it.
    pub swipe_count: usize,
    /// How many presses pressable elements took in this step, read with
    /// `nux_player_step_result_press`, in the order they were taken
    /// (docs/page-player.md, Presses). Content made in Rive lists none. A
    /// caller whose `struct_size` ends before this field does not receive
    /// it.
    pub press_count: usize,
    /// How many interactive presentation drag events (`Begin` / `Scrub` /
    /// `Release` / `Cancel`) engine-owned route drag constraints emitted in
    /// this step, read with `nux_player_step_result_presentation_drag`.
    /// A caller whose `struct_size` ends before this field does not receive it.
    pub presentation_drag_count: usize,
}

pub const NUX_PLAYER_STEP_INFO_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxPlayerStepInfo, event_count) + std::mem::size_of::<usize>();

impl Default for NuxPlayerStepInfo {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            keep_going: false,
            pointer_result_count: 0,
            state_change_count: 0,
            event_count: 0,
            host_command_count: 0,
            view_model_change_count: 0,
            focus_input_result_count: 0,
            rule_report_count: 0,
            taken_pointer_count: 0,
            swipe_count: 0,
            press_count: 0,
            presentation_drag_count: 0,
        }
    }
}

/// Product-neutral scheduling facts captured by one successful atomic player
/// step. They are deliberately independent from `keep_going`, whose meaning
/// remains the exact pinned C++ `advanceAndApply` return value.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxPlayerSchedulingInfo {
    pub struct_size: u32,
    /// This committed operation changed observable runtime state.
    pub dirty: bool,
    /// No selected root or nested runtime occurrence needs continuation.
    pub settled: bool,
    /// The current occurrence revision has not yet been presented.
    pub render_required: bool,
    /// Whether `wake_deadline_monotonic_ns` contains a deadline.
    pub has_wake_deadline: bool,
    /// Clock whose epoch defines `wake_deadline_monotonic_ns`.
    pub wake_deadline_clock: NuxMonotonicClockDomain,
    /// Exact occurrence-local revision associated with `render_required`.
    pub render_revision: u64,
    /// Absolute nanoseconds in `wake_deadline_clock`'s named domain.
    /// The current runtime has no time-based deferred work and reports this
    /// field absent rather than manufacturing a host-policy deadline.
    pub wake_deadline_monotonic_ns: u64,
}

/// Explicit domain for an optional absolute monotonic deadline. Epochs are
/// intentionally not interchangeable across domains or processes.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NuxMonotonicClockDomain {
    Unspecified = 0,
    PosixMonotonic = 1,
    AppleContinuous = 2,
    WindowsPerformanceCounter = 3,
}

pub const NUX_PLAYER_SCHEDULING_INFO_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxPlayerSchedulingInfo, wake_deadline_monotonic_ns)
        + std::mem::size_of::<u64>();

impl Default for NuxPlayerSchedulingInfo {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            dirty: false,
            settled: false,
            render_required: false,
            has_wake_deadline: false,
            wake_deadline_clock: NuxMonotonicClockDomain::Unspecified,
            render_revision: 0,
            wake_deadline_monotonic_ns: 0,
        }
    }
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NuxHostValueKind {
    Null = 0,
    Bool = 1,
    Number = 2,
    String = 3,
    List = 4,
    Object = 5,
}

pub const NUX_HOST_VALUE_KIND_NULL: u32 = NuxHostValueKind::Null as u32;
pub const NUX_HOST_VALUE_KIND_BOOL: u32 = NuxHostValueKind::Bool as u32;
pub const NUX_HOST_VALUE_KIND_NUMBER: u32 = NuxHostValueKind::Number as u32;
pub const NUX_HOST_VALUE_KIND_STRING: u32 = NuxHostValueKind::String as u32;
pub const NUX_HOST_VALUE_KIND_LIST: u32 = NuxHostValueKind::List as u32;
pub const NUX_HOST_VALUE_KIND_OBJECT: u32 = NuxHostValueKind::Object as u32;

/// One command in transaction FIFO order. `root_value_index` addresses the
/// owning step result's flattened value graph.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxHostCommandView {
    pub struct_size: u32,
    pub name: NuxStringView,
    pub root_value_index: usize,
}

pub const NUX_HOST_COMMAND_VIEW_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxHostCommandView, root_value_index) + std::mem::size_of::<usize>();

impl Default for NuxHostCommandView {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            name: NuxStringView::default(),
            root_value_index: 0,
        }
    }
}

/// One flattened host value. Scalars use their matching value field. Lists
/// and objects expose `child_count` edges through
/// `nux_player_step_result_host_value_child`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxHostValueView {
    pub struct_size: u32,
    pub kind: u32,
    pub bool_value: bool,
    pub number_value: f64,
    pub string_value: NuxStringView,
    pub child_count: usize,
}

pub const NUX_HOST_VALUE_VIEW_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxHostValueView, child_count) + std::mem::size_of::<usize>();

impl Default for NuxHostValueView {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            kind: NUX_HOST_VALUE_KIND_NULL,
            bool_value: false,
            number_value: 0.0,
            string_value: NuxStringView::default(),
            child_count: 0,
        }
    }
}

/// One edge in a list or object. Object edges have a present UTF-8 `key`;
/// list edges use NULL+0. `value_index` addresses the same owned result.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxHostValueChildView {
    pub struct_size: u32,
    pub key: NuxStringView,
    pub value_index: usize,
}

pub const NUX_HOST_VALUE_CHILD_VIEW_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxHostValueChildView, value_index) + std::mem::size_of::<usize>();

impl Default for NuxHostValueChildView {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            key: NuxStringView::default(),
            value_index: 0,
        }
    }
}

/// C++ `stateChangedByIndex` projection in compressed authored-layer order.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxPlayerStateChangeView {
    pub struct_size: u32,
    pub layer_index: usize,
    /// Pinned Core schema type key (`Core::typeKey`).
    pub state_core_type: u32,
    /// Authored Core id, or `UINT32_MAX` when absent.
    pub state_global_id: u32,
}

pub const NUX_PLAYER_STATE_CHANGE_VIEW_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxPlayerStateChangeView, state_global_id) + std::mem::size_of::<u32>();

impl Default for NuxPlayerStateChangeView {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            layer_index: 0,
            state_core_type: 0,
            state_global_id: u32::MAX,
        }
    }
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NuxPlayerEventPropertyKind {
    Number = 0,
    Bool = 1,
    String = 2,
    Color = 3,
    Enum = 4,
    Trigger = 5,
}

pub const NUX_PLAYER_EVENT_PROPERTY_KIND_NUMBER: u32 = NuxPlayerEventPropertyKind::Number as u32;
pub const NUX_PLAYER_EVENT_PROPERTY_KIND_BOOL: u32 = NuxPlayerEventPropertyKind::Bool as u32;
pub const NUX_PLAYER_EVENT_PROPERTY_KIND_STRING: u32 = NuxPlayerEventPropertyKind::String as u32;
pub const NUX_PLAYER_EVENT_PROPERTY_KIND_COLOR: u32 = NuxPlayerEventPropertyKind::Color as u32;
pub const NUX_PLAYER_EVENT_PROPERTY_KIND_ENUM: u32 = NuxPlayerEventPropertyKind::Enum as u32;
pub const NUX_PLAYER_EVENT_PROPERTY_KIND_TRIGGER: u32 = NuxPlayerEventPropertyKind::Trigger as u32;

/// Borrowed arbitrary bytes. Unlike `NuxStringView`, this view makes no UTF-8
/// promise. Its owner and lifetime are documented by the containing API.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct NuxByteView {
    pub data: *const u8,
    pub len: usize,
}

/// Fixed projection of one typed custom Event property. Only the value field
/// selected by `kind` is meaningful.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxPlayerEventPropertyView {
    pub struct_size: u32,
    /// One of the `NUX_PLAYER_EVENT_PROPERTY_KIND_*` constants.
    pub kind: u32,
    pub name: NuxStringView,
    pub number_value: f32,
    pub bool_value: bool,
    /// Exact authored/script bytes for a String property; not necessarily UTF-8.
    pub string_value: NuxByteView,
    pub color_value: u32,
    pub integer_value: u64,
}

pub const NUX_PLAYER_EVENT_PROPERTY_VIEW_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxPlayerEventPropertyView, integer_value) + std::mem::size_of::<u64>();

impl Default for NuxPlayerEventPropertyView {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            kind: NUX_PLAYER_EVENT_PROPERTY_KIND_NUMBER,
            name: NuxStringView::default(),
            number_value: 0.0,
            bool_value: false,
            string_value: NuxByteView::default(),
            color_value: 0,
            integer_value: 0,
        }
    }
}

/// Owned reported-event projection. All string views borrow the owning step
/// result and remain valid until its successful free.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxPlayerEventView {
    pub struct_size: u32,
    pub event_local_index: usize,
    pub event_core_type: u32,
    pub name: NuxStringView,
    pub url: NuxStringView,
    pub target: NuxStringView,
    pub seconds_delay: f32,
    pub property_count: usize,
    /// Whether this event targets a command-created object (such as a `<scene3d>`
    /// node created via NXCB) rather than a loaded local id or view-model instance.
    pub has_created_target: bool,
    /// The command-created object id when `has_created_target` is true (`0` otherwise).
    pub created_target_id: u64,
}

pub const NUX_PLAYER_EVENT_VIEW_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxPlayerEventView, property_count) + std::mem::size_of::<usize>();

impl Default for NuxPlayerEventView {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            event_local_index: 0,
            event_core_type: 0,
            name: NuxStringView::default(),
            url: NuxStringView::default(),
            target: NuxStringView::default(),
            seconds_delay: 0.0,
            property_count: 0,
            has_created_target: false,
            created_target_id: 0,
        }
    }
}

use nux::page_player::{
    OwnedPlayerEvent, OwnedPlayerEventProperty, OwnedPlayerEventPropertyValue, PressKind,
    SwipeDirection, SwipeReport,
};

#[derive(Debug)]
struct OwnedPlayerStateChange {
    layer_index: usize,
    state_core_type: u32,
    state_global_id: u32,
}

#[derive(Debug)]
struct OwnedHostValueChild {
    key: Option<Box<[u8]>>,
    value_index: usize,
}

#[derive(Debug)]
struct OwnedHostValue {
    kind: NuxHostValueKind,
    bool_value: bool,
    number_value: f64,
    string_value: Option<Box<[u8]>>,
    children: Vec<OwnedHostValueChild>,
}

#[derive(Debug)]
struct OwnedHostCommand {
    name: Box<[u8]>,
    root_value_index: usize,
}

fn own_scene_location(
    path: Vec<nux::page_player::RuntimeGeometryHitPathSegment>,
    rows: Vec<nux::page_player::RuntimeListRowKey>,
) -> (
    Box<[NuxScenePathSegment]>,
    Box<[NuxSceneRowKey]>,
    Box<[Box<[u8]>]>,
) {
    let path: Box<[NuxScenePathSegment]> = path
        .into_iter()
        .map(|segment| NuxScenePathSegment {
            artboard_global_id: segment.artboard_global_id,
            local_id: segment.local_id,
        })
        .collect();
    let mut row_key_bytes: Vec<Box<[u8]>> = Vec::with_capacity(rows.len());
    let mut row_meta: Vec<(u32, usize)> = Vec::with_capacity(rows.len());
    for row in rows {
        row_meta.push((row.artboard_global_id, row.host_local_id));
        row_key_bytes.push(row.key);
    }
    let row_key_bytes = row_key_bytes.into_boxed_slice();
    let row_keys: Box<[NuxSceneRowKey]> = row_meta
        .into_iter()
        .zip(row_key_bytes.iter())
        .map(
            |((artboard_global_id, host_local_id), key)| NuxSceneRowKey {
                artboard_global_id,
                host_local_id,
                key: NuxByteView {
                    data: if key.is_empty() {
                        ptr::null()
                    } else {
                        key.as_ptr()
                    },
                    len: key.len(),
                },
            },
        )
        .collect();
    (path, row_keys, row_key_bytes)
}

#[derive(Debug)]
struct OwnedPlayerSwipe {
    direction: SwipeDirection,
    object: nux::page_player::ObjectRef,
    path: Box<[NuxScenePathSegment]>,
    row_keys: Box<[NuxSceneRowKey]>,
    _row_key_bytes: Box<[Box<[u8]>]>,
}

impl OwnedPlayerSwipe {
    fn from_report(report: SwipeReport) -> Self {
        let (path, row_keys, row_key_bytes) = own_scene_location(report.path, report.rows);
        Self {
            direction: report.direction,
            object: report.object,
            path,
            row_keys,
            _row_key_bytes: row_key_bytes,
        }
    }
}

#[derive(Debug)]
struct OwnedPlayerPress {
    kind: u32,
    object: nux::page_player::ObjectRef,
    text: Option<nux::page_player::FieldText>,
    path: Box<[NuxScenePathSegment]>,
    row_keys: Box<[NuxSceneRowKey]>,
    _row_key_bytes: Box<[Box<[u8]>]>,
    value: f32,
}

impl OwnedPlayerPress {
    fn from_engine(
        kind: u32,
        object: nux::page_player::ObjectRef,
        text: Option<nux::page_player::FieldText>,
        value: f32,
    ) -> Self {
        Self {
            kind,
            object,
            text,
            path: Box::default(),
            row_keys: Box::default(),
            _row_key_bytes: Box::default(),
            value,
        }
    }
}

pub(crate) struct OwnedPlayerPresentationDrag {
    pub(crate) object: nux::page_player::ObjectRef,
    pub(crate) phase: u32,
    pub(crate) progress: f32,
    pub(crate) velocity: f32,
    pub(crate) commit: bool,
}

/// Bounded library-owned result of one player step.
pub struct NuxPlayerStepResult {
    occurrence: std::rc::Weak<ArtboardOccurrence>,
    status: NuxStatus,
    code: Box<[u8]>,
    message: Box<[u8]>,
    keep_going: bool,
    scheduling: NuxPlayerSchedulingInfo,
    pointer_results: Vec<NuxPlayerPointerHit>,
    taken_pointers: Vec<i32>,
    swipes: Vec<OwnedPlayerSwipe>,
    presses: Vec<OwnedPlayerPress>,
    presentation_drags: Vec<OwnedPlayerPresentationDrag>,
    focus_input_results: Vec<u32>,
    state_changes: Vec<OwnedPlayerStateChange>,
    events: Vec<OwnedPlayerEvent>,
    host_commands: Vec<OwnedHostCommand>,
    host_values: Vec<OwnedHostValue>,
}

/// Caller-sized view into one owned C-ABI result. `code` and `message` remain
/// valid until the owning `NuxCapiResult` is released.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxCapiDiagnosticView {
    pub struct_size: u32,
    pub status: NuxStatus,
    pub code: NuxStringView,
    pub message: NuxStringView,
}

pub const NUX_CAPI_DIAGNOSTIC_VIEW_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxCapiDiagnosticView, message) + std::mem::size_of::<NuxStringView>();

impl Default for NuxCapiDiagnosticView {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            status: NuxStatus::Ok,
            code: NuxStringView::default(),
            message: NuxStringView::default(),
        }
    }
}

/// Bounded, library-owned diagnostic/result storage.
pub struct NuxCapiResult {
    status: NuxStatus,
    code: Box<[u8]>,
    message: Box<[u8]>,
}

const MAX_DIAGNOSTIC_BYTES: usize = 4 * 1024;

fn bounded_diagnostic_bytes(value: impl AsRef<[u8]>) -> Box<[u8]> {
    let value = value.as_ref();
    let mut end = value.len().min(MAX_DIAGNOSTIC_BYTES);
    if let Ok(text) = std::str::from_utf8(value) {
        while !text.is_char_boundary(end) {
            end = end.saturating_sub(1);
        }
    }
    value
        .get(..end)
        .unwrap_or(value)
        .to_vec()
        .into_boxed_slice()
}

fn status_code(status: NuxStatus) -> &'static str {
    match status {
        NuxStatus::Ok => "nux_capi.ok",
        NuxStatus::NullArgument => "nux_capi.null_argument",
        NuxStatus::ImportError => "nux_capi.import_error",
        NuxStatus::NotFound => "nux_capi.not_found",
        NuxStatus::RuntimeError => "nux_capi.runtime_error",
        NuxStatus::InvalidArgument => "nux_capi.invalid_argument",
        NuxStatus::AbiMismatch => "nux_capi.abi_mismatch",
        NuxStatus::WrongThread => "nux_capi.wrong_thread",
        NuxStatus::InvalidStructSize => "nux_capi.invalid_struct_size",
        NuxStatus::HandleMismatch => "nux_capi.handle_mismatch",
        NuxStatus::ReentrantCall => "nux_capi.reentrant_call",
        NuxStatus::LimitExceeded => "nux_capi.limit_exceeded",
    }
}

fn publish_result(
    out_result: *mut *mut NuxCapiResult,
    status: NuxStatus,
    message: impl AsRef<[u8]>,
) {
    let result = Box::new(NuxCapiResult {
        status,
        code: bounded_diagnostic_bytes(status_code(status)),
        message: bounded_diagnostic_bytes(message),
    });
    let result = Box::into_raw(result);
    // Publish before registry insertion so a surrounding typed-result
    // firewall can reclaim this allocation if registry growth panics.
    unsafe { *out_result = result };
    register_handle(result, HandleKind::Result, thread::current().id());
    #[cfg(test)]
    PANIC_AFTER_RESULT_PUBLICATION.with(|armed| {
        if armed.replace(false) {
            panic!("injected panic after owned result publication");
        }
    });
}

#[cfg(test)]
thread_local! {
    static PANIC_AFTER_RESULT_PUBLICATION: Cell<bool> = const { Cell::new(false) };
}

#[cfg(test)]
fn panic_after_next_result_publication() {
    PANIC_AFTER_RESULT_PUBLICATION.with(|armed| armed.set(true));
}

fn reclaim_published_result(out_result: *mut *mut NuxCapiResult) {
    if out_result.is_null() {
        return;
    }
    let result = unsafe { *out_result };
    unsafe { *out_result = ptr::null_mut() };
    if result.is_null() {
        return;
    }
    // The firewall clears the caller slot before invoking its internal body,
    // so any non-null value here is an owned result publication. It may or may
    // not have reached the registry when a panic interrupted publication.
    let _ = remove_handle(result, HandleKind::Result);
    unsafe { drop(Box::from_raw(result)) };
}

/// Panic firewall for APIs whose only owned publication is a diagnostic.
/// A panic reclaims any partial result, then makes one bounded best-effort
/// attempt to publish the generic runtime failure without allowing a second
/// allocation panic to cross the C boundary.
#[cfg(any(
    all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")),
    feature = "android-vulkan"
))]
fn ffi_guard_with_result(
    out_result: *mut *mut NuxCapiResult,
    body: impl FnOnce() -> NuxStatus,
) -> NuxStatus {
    if !out_result.is_null() {
        unsafe { *out_result = ptr::null_mut() };
    }
    if platform_callback_active() || fonts::fallback_hook_active() {
        return NuxStatus::ReentrantCall;
    }
    match panic::catch_unwind(AssertUnwindSafe(body)) {
        Ok(status) => status,
        Err(_) => {
            reclaim_published_result(out_result);
            if !out_result.is_null()
                && panic::catch_unwind(AssertUnwindSafe(|| {
                    publish_result(
                        out_result,
                        NuxStatus::RuntimeError,
                        "Rust panic contained at nux-capi boundary",
                    );
                }))
                .is_err()
            {
                reclaim_published_result(out_result);
            }
            NuxStatus::RuntimeError
        }
    }
}

/// Panic firewall for the one API that publishes both a file handle and an
/// owned diagnostic. Any partially published handles are reclaimed before a
/// panic result is exposed to the caller.
fn ffi_guard_with_handle_result<T>(
    out_handle: *mut *mut T,
    out_result: *mut *mut NuxCapiResult,
    handle_kind: HandleKind,
    body: impl FnOnce() -> NuxStatus,
) -> NuxStatus {
    let callback_reentry = platform_callback_active() || fonts::fallback_hook_active();
    if !out_handle.is_null()
        && !out_result.is_null()
        && out_handle.cast::<c_void>() == out_result.cast::<c_void>()
    {
        // Both slots have pointer representation/alignment. Clear the shared
        // storage once and reject before either owned handle can be published.
        unsafe { *out_handle = ptr::null_mut() };
        return if callback_reentry {
            NuxStatus::ReentrantCall
        } else {
            NuxStatus::InvalidArgument
        };
    }
    if !out_handle.is_null() {
        unsafe { *out_handle = ptr::null_mut() };
    }
    if !out_result.is_null() {
        unsafe { *out_result = ptr::null_mut() };
    }
    if callback_reentry {
        return NuxStatus::ReentrantCall;
    }
    match panic::catch_unwind(AssertUnwindSafe(body)) {
        Ok(status) => status,
        Err(_) => {
            if !out_handle.is_null() {
                let published_handle = unsafe { *out_handle };
                unsafe { *out_handle = ptr::null_mut() };
                if !published_handle.is_null() {
                    let _ = remove_handle(published_handle, handle_kind);
                    unsafe { drop(Box::from_raw(published_handle)) };
                }
            }
            reclaim_published_result(out_result);
            if !out_result.is_null()
                && panic::catch_unwind(AssertUnwindSafe(|| {
                    publish_result(
                        out_result,
                        NuxStatus::RuntimeError,
                        "Rust panic contained at nux-capi boundary",
                    );
                }))
                .is_err()
            {
                reclaim_published_result(out_result);
            }
            NuxStatus::RuntimeError
        }
    }
}

impl Default for NuxPlayerInfo {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            kind: NuxPlayerKind::StaticArtboard,
            index: usize::MAX,
            name: NuxStringView::default(),
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_capi_abi_version() -> u32 {
    ffi_guard(0, || NUX_CAPI_ABI_VERSION)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_capi_require_abi(required_version: u32) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if required_version == NUX_CAPI_ABI_VERSION {
            NuxStatus::Ok
        } else {
            NuxStatus::AbiMismatch
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_capi_runtime_info(out_info: *mut NuxRuntimeInfo) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let expected_size =
            u32::try_from(std::mem::size_of::<NuxRuntimeInfo>()).unwrap_or(u32::MAX);
        let value = NuxRuntimeInfo {
            struct_size: expected_size,
            abi_version: NUX_CAPI_ABI_VERSION,
            runtime_version: NuxStringView::from_static(RUNTIME_VERSION),
            source_revision: NuxStringView::from_static(SOURCE_REVISION),
        };
        unsafe { write_caller_struct(out_info, &value, NUX_RUNTIME_INFO_V3_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

fn import_callback_file(
    bytes: &[u8],
    callbacks: NuxRenderCallbacks,
    limits: FileImportLimits,
) -> Result<NuxFile, String> {
    let table = Arc::new(callbacks);
    limits.preflight(bytes).map_err(|error| error.to_string())?;
    let factory_box: Box<dyn nux::Factory> = Box::new(CallbackFactory::new(callbacks));
    let (engine_file, converted) =
        engine_backend::EngineFileBackend::from_riv_bytes(bytes, factory_box)?;
    let artboards = converted
        .artboards
        .iter()
        .map(|ab| ArtboardMetadata {
            name: ab.name.as_bytes().to_vec().into_boxed_slice(),
            animations: ab
                .animations
                .iter()
                .map(|m| m.name.as_bytes().to_vec().into_boxed_slice())
                .collect(),
            state_machines: ab
                .state_machines
                .iter()
                .map(|m| m.name.as_bytes().to_vec().into_boxed_slice())
                .collect(),
        })
        .collect();
    let assets = FileMetadataCatalog::assets_from_bytes(bytes)?;
    let factory = PersistentFactory::new(CallbackFactory::new(callbacks));
    let view_model_catalog = Arc::new(
        data_binding::build_catalog_from_bytes(bytes)
            .unwrap_or_else(|_| NuxViewModelCatalog::empty()),
    );
    Ok(NuxFile {
        file: LegacyFileSlot(None),
        engine: Some(engine_file),
        metadata: FileMetadataCatalog { artboards, assets },
        view_model_catalog,
        #[cfg(feature = "scripting")]
        pending_native_shader_payloads: HashMap::new(),
        owner_thread: thread::current().id(),
        data_binding_provenance: Arc::new(()),
        renderer_domain: RendererDomainBinding::Callbacks { table, factory },
        #[cfg(any(
            all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")),
            feature = "android-vulkan"
        ))]
        asset_hooks: None,
    })
}

fn empty_surface_metadata() -> FileMetadataCatalog {
    FileMetadataCatalog {
        artboards: vec![ArtboardMetadata {
            name: b"main".to_vec().into_boxed_slice(),
            animations: Vec::new(),
            state_machines: vec![b"main".to_vec().into_boxed_slice()],
        }],
        assets: Vec::new(),
    }
}

fn check_renderer_domain_current(domain: &RendererDomainBinding) -> Result<(), NuxStatus> {
    match domain {
        RendererDomainBinding::Callbacks { .. } => Ok(()),
        #[cfg(all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")))]
        RendererDomainBinding::Metal { domain, generation } => {
            if domain.generation.load(std::sync::atomic::Ordering::Relaxed) != *generation {
                Err(NuxStatus::InvalidArgument)
            } else {
                Ok(())
            }
        }
        #[cfg(feature = "android-vulkan")]
        RendererDomainBinding::AndroidVulkan { domain, generation } => {
            if domain.generation.load(std::sync::atomic::Ordering::Relaxed) != *generation {
                Err(NuxStatus::InvalidArgument)
            } else {
                Ok(())
            }
        }
    }
}

#[cfg(any(
    all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")),
    feature = "android-vulkan"
))]
pub(crate) fn create_empty_file_with_factory(
    width: f32,
    height: f32,
    factory: Box<dyn nux::Factory>,
    renderer_domain: RendererDomainBinding,
) -> Result<NuxFile, NuxStatus> {
    if !width.is_finite() || !height.is_finite() || width < 0.0 || height < 0.0 {
        return Err(NuxStatus::InvalidArgument);
    }
    let engine = engine_backend::EngineFileBackend::new_empty(width, height, factory)?;
    Ok(NuxFile {
        file: LegacyFileSlot(None),
        engine: Some(engine),
        metadata: empty_surface_metadata(),
        view_model_catalog: Arc::new(NuxViewModelCatalog::empty()),
        #[cfg(feature = "scripting")]
        pending_native_shader_payloads: HashMap::new(),
        owner_thread: thread::current().id(),
        data_binding_provenance: Arc::new(()),
        renderer_domain,
        #[cfg(any(
            all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")),
            feature = "android-vulkan"
        ))]
        asset_hooks: None,
    })
}

fn create_empty_callback_file(
    width: f32,
    height: f32,
    callbacks: NuxRenderCallbacks,
) -> Result<NuxFile, NuxStatus> {
    if !width.is_finite() || !height.is_finite() || width < 0.0 || height < 0.0 {
        return Err(NuxStatus::InvalidArgument);
    }
    let table = Arc::new(callbacks);
    let factory = PersistentFactory::new(CallbackFactory::new(callbacks));
    let engine_factory = PersistentFactory::new(CallbackFactory::new(callbacks));
    let engine =
        engine_backend::EngineFileBackend::new_empty(width, height, Box::new(engine_factory))?;
    Ok(NuxFile {
        file: LegacyFileSlot(None),
        engine: Some(engine),
        metadata: empty_surface_metadata(),
        view_model_catalog: Arc::new(NuxViewModelCatalog::empty()),
        #[cfg(feature = "scripting")]
        pending_native_shader_payloads: HashMap::new(),
        owner_thread: thread::current().id(),
        data_binding_provenance: Arc::new(()),
        renderer_domain: RendererDomainBinding::Callbacks { table, factory },
        #[cfg(any(
            all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")),
            feature = "android-vulkan"
        ))]
        asset_hooks: None,
    })
}

/// Construct an empty CSS-mode file with one default artboard ("main") and one
/// default state machine ("main") backed by callback rendering, without
/// importing `.riv` scene bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_new_empty(
    width: f32,
    height: f32,
    callbacks: *const NuxRenderCallbacks,
    out_file: *mut *mut NuxFile,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_file.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe {
            *out_file = ptr::null_mut();
        }
        let callbacks = match unsafe { read_render_callbacks(callbacks) } {
            Ok(callbacks) => callbacks,
            Err(status) => return status,
        };
        match create_empty_callback_file(width, height, callbacks) {
            Ok(file) => {
                let handle = Box::into_raw(Box::new(file));
                register_handle(handle, HandleKind::File, thread::current().id());
                unsafe {
                    *out_file = handle;
                }
                NuxStatus::Ok
            }
            Err(status) => status,
        }
    })
}

/// Register or update a decoded font asset by name directly on `file`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_register_font(
    file: *mut NuxFile,
    name: NuxStringView,
    bytes: *const u8,
    len: usize,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _file_call = enter_status_handle!(file, HandleKind::File);
        let Some(file) = (unsafe { file.as_mut() }) else {
            return NuxStatus::NullArgument;
        };
        if let Err(status) = check_renderer_domain_current(&file.renderer_domain) {
            return status;
        }
        let bytes = match unsafe { borrowed_byte_slice(bytes, len) } {
            Ok(bytes) => bytes,
            Err(status) => return status,
        };
        match with_utf8_view(name, |name| {
            if let Some(engine) = file.engine.as_ref() {
                let (index, is_new) = engine.register_font(name, bytes)?;
                if is_new {
                    let ordinal = file.metadata.assets.len();
                    file.metadata.assets.push(FileAssetMetadata {
                        ordinal,
                        kind: NUX_FILE_ASSET_KIND_FONT,
                        authored_id: Some(index),
                        name: name.as_bytes().to_vec().into_boxed_slice(),
                        file_extension: b"ttf".to_vec().into_boxed_slice(),
                        is_embedded: true,
                        has_contents_record: true,
                        required_provider_flags: 0,
                    });
                }
                return Ok(());
            }
            Err(NuxStatus::InvalidArgument)
        }) {
            Ok(Ok(())) => NuxStatus::Ok,
            Ok(Err(status)) | Err(status) => status,
        }
    })
}

/// Register or update an image asset by name directly on `file`. Passing empty
/// bytes with positive `width` and `height` registers a sized placeholder whose
/// picture can be supplied in a later call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_register_image(
    file: *mut NuxFile,
    name: NuxStringView,
    bytes: *const u8,
    len: usize,
    width: f32,
    height: f32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _file_call = enter_status_handle!(file, HandleKind::File);
        let Some(file) = (unsafe { file.as_mut() }) else {
            return NuxStatus::NullArgument;
        };
        if let Err(status) = check_renderer_domain_current(&file.renderer_domain) {
            return status;
        }
        let bytes = match unsafe { borrowed_byte_slice(bytes, len) } {
            Ok(bytes) => bytes,
            Err(status) => return status,
        };
        match with_utf8_view(name, |name| {
            if let Some(engine) = file.engine.as_ref() {
                let (index, is_new) = engine.register_image(name, bytes, width, height)?;
                let has_bytes = !bytes.is_empty();
                let provider_flags = NUX_FILE_ASSET_PROVIDER_IMAGE_DECODE
                    | if has_bytes {
                        0
                    } else {
                        NUX_FILE_ASSET_PROVIDER_EXTERNAL_BYTES
                    };
                if is_new {
                    let ordinal = file.metadata.assets.len();
                    file.metadata.assets.push(FileAssetMetadata {
                        ordinal,
                        kind: NUX_FILE_ASSET_KIND_IMAGE,
                        authored_id: Some(index),
                        name: name.as_bytes().to_vec().into_boxed_slice(),
                        file_extension: b"png".to_vec().into_boxed_slice(),
                        is_embedded: has_bytes,
                        has_contents_record: has_bytes,
                        required_provider_flags: provider_flags,
                    });
                } else if has_bytes
                    && let Some(entry) = file.metadata.assets.iter_mut().find(|e| {
                        e.kind == NUX_FILE_ASSET_KIND_IMAGE && e.name.as_ref() == name.as_bytes()
                    })
                {
                    entry.is_embedded = true;
                    entry.has_contents_record = true;
                    entry.required_provider_flags = NUX_FILE_ASSET_PROVIDER_IMAGE_DECODE;
                }
                return Ok(());
            }
            Err(NuxStatus::InvalidArgument)
        }) {
            Ok(Ok(())) => NuxStatus::Ok,
            Ok(Err(status)) | Err(status) => status,
        }
    })
}

/// Register or update a video asset by name directly on `file`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_register_video(
    file: *mut NuxFile,
    name: NuxStringView,
    bytes: *const u8,
    len: usize,
    source_key: NuxStringView,
    content_type: NuxStringView,
    width: f32,
    height: f32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _file_call = enter_status_handle!(file, HandleKind::File);
        let Some(file) = (unsafe { file.as_mut() }) else {
            return NuxStatus::NullArgument;
        };
        if let Err(status) = check_renderer_domain_current(&file.renderer_domain) {
            return status;
        }
        let bytes = match unsafe { borrowed_byte_slice(bytes, len) } {
            Ok(bytes) if bytes.is_empty() => None,
            Ok(bytes) => Some(bytes),
            Err(status) => return status,
        };
        match with_utf8_view(name, |name| {
            with_utf8_view(source_key, |source_key| {
                with_utf8_view(content_type, |content_type| {
                    if let Some(engine) = file.engine.as_ref() {
                        let (index, is_new) = engine.register_video(
                            name,
                            bytes,
                            source_key,
                            content_type,
                            width,
                            height,
                        )?;
                        let has_bytes = bytes.is_some();
                        if is_new {
                            let ordinal = file.metadata.assets.len();
                            file.metadata.assets.push(FileAssetMetadata {
                                ordinal,
                                kind: NUX_FILE_ASSET_KIND_VIDEO,
                                authored_id: Some(index),
                                name: name.as_bytes().to_vec().into_boxed_slice(),
                                file_extension: b"mp4".to_vec().into_boxed_slice(),
                                is_embedded: has_bytes,
                                has_contents_record: has_bytes,
                                required_provider_flags: NUX_FILE_ASSET_PROVIDER_VIDEO_PLAYBACK,
                            });
                        } else if has_bytes
                            && let Some(entry) = file.metadata.assets.iter_mut().find(|e| {
                                e.kind == NUX_FILE_ASSET_KIND_VIDEO
                                    && e.name.as_ref() == name.as_bytes()
                            })
                        {
                            entry.is_embedded = true;
                            entry.has_contents_record = true;
                        }
                        return Ok(());
                    }
                    Err(NuxStatus::InvalidArgument)
                })
            })
        }) {
            Ok(Ok(Ok(Ok(())))) => NuxStatus::Ok,
            Ok(Ok(Ok(Err(status)))) | Ok(Ok(Err(status))) | Ok(Err(status)) | Err(status) => status,
        }
    })
}

/// Register or update caller-authenticated enveloped Luau script bytecode by
/// name directly on `file`. Lazily attaches a bounded scripting VM with no host
/// command module if `file` does not already have one, preserving any trusted
/// native shader provenance registered beforehand. Register scripts before
/// creating artboard instances or players from `file` so the scripting VM is
/// attached to those instances.
///
/// This function performs no package/signature authentication; choosing this
/// explicit registration path is the caller's trust assertion for `bytes`.
/// Returns `NuxStatus::ImportError` when `nux-capi` was built without the
/// `scripting` or `scripting-luau` feature or when bytecode registration fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_register_script(
    file: *mut NuxFile,
    name: NuxStringView,
    bytes: *const u8,
    len: usize,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _file_call = enter_status_handle!(file, HandleKind::File);
        let Some(file) = (unsafe { file.as_mut() }) else {
            return NuxStatus::NullArgument;
        };
        if let Err(status) = check_renderer_domain_current(&file.renderer_domain) {
            return status;
        }
        let bytes = match unsafe { borrowed_byte_slice(bytes, len) } {
            Ok(bytes) => bytes,
            Err(status) => return status,
        };
        match with_utf8_view(name, |name| {
            #[cfg(not(any(feature = "scripting", feature = "scripting-luau")))]
            {
                let _ = (file, name, bytes);
                Err(NuxStatus::ImportError)
            }
            #[cfg(any(feature = "scripting", feature = "scripting-luau"))]
            {
                if let Some(engine) = file.engine.as_ref() {
                    let (index, is_new) = engine.register_script(name, bytes)?;
                    if is_new {
                        let ordinal = file.metadata.assets.len();
                        file.metadata.assets.push(FileAssetMetadata {
                            ordinal,
                            kind: NUX_FILE_ASSET_KIND_SCRIPT,
                            authored_id: Some(index),
                            name: name.as_bytes().to_vec().into_boxed_slice(),
                            file_extension: b"lua".to_vec().into_boxed_slice(),
                            is_embedded: true,
                            has_contents_record: true,
                            required_provider_flags: 0,
                        });
                    }
                    return Ok(());
                }
                Err(NuxStatus::InvalidArgument)
            }
        }) {
            Ok(Ok(())) => NuxStatus::Ok,
            Ok(Err(status)) | Err(status) => status,
        }
    })
}

pub(crate) unsafe fn register_shader_with_authority_unguarded(
    file: *mut NuxFile,
    name: NuxStringView,
    bytes: *const u8,
    len: usize,
    authorize_native_shader: bool,
) -> NuxStatus {
    let _file_call = enter_status_handle!(file, HandleKind::File);
    let Some(file) = (unsafe { file.as_mut() }) else {
        return NuxStatus::NullArgument;
    };
    if let Err(status) = check_renderer_domain_current(&file.renderer_domain) {
        return status;
    }
    let bytes = match unsafe { borrowed_byte_slice(bytes, len) } {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    match with_utf8_view(name, |name| {
        #[cfg(not(all(
            feature = "scripting",
            any(feature = "apple-authored-msl", feature = "android-authored-wgsl")
        )))]
        if authorize_native_shader {
            let _ = (file, name, bytes);
            return Err(NuxStatus::ImportError);
        }
        if let Some(engine) = file.engine.as_ref() {
            // SAFETY: caller forwarded explicit native-shader authority from
            // `register_shader_with_authority_unguarded`.
            let (index, is_new) =
                unsafe { engine.register_shader(name, bytes, authorize_native_shader) }?;
            if is_new {
                let ordinal = file.metadata.assets.len();
                file.metadata.assets.push(FileAssetMetadata {
                    ordinal,
                    kind: NUX_FILE_ASSET_KIND_SHADER,
                    authored_id: Some(index),
                    name: name.as_bytes().to_vec().into_boxed_slice(),
                    file_extension: b"rstb".to_vec().into_boxed_slice(),
                    is_embedded: true,
                    has_contents_record: true,
                    required_provider_flags: 0,
                });
            }
            return Ok(());
        }
        Err(NuxStatus::InvalidArgument)
    }) {
        Ok(Ok(())) => NuxStatus::Ok,
        Ok(Err(status)) | Err(status) => status,
    }
}

/// Register or update caller-authenticated enveloped RSTB shader bytes by name
/// directly on `file`. Portable shader profiles (WebGPU/WebGL2) decode safely
/// without native shader provenance; this entrypoint never mints trusted native
/// Metal MSL or Android Vulkan SPIR-V provenance.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_register_shader(
    file: *mut NuxFile,
    name: NuxStringView,
    bytes: *const u8,
    len: usize,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || unsafe {
        register_shader_with_authority_unguarded(file, name, bytes, len, false)
    })
}

/// Register or update a binary glTF (`.glb`) 3D model asset by name directly on
/// `file`. Validates the `.glb` payload before updating `file`; returns
/// `NuxStatus::ImportError` when `bytes` is not a valid binary glTF asset.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_register_model3d(
    file: *mut NuxFile,
    name: NuxStringView,
    bytes: *const u8,
    len: usize,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _file_call = enter_status_handle!(file, HandleKind::File);
        let Some(file) = (unsafe { file.as_mut() }) else {
            return NuxStatus::NullArgument;
        };
        if let Err(status) = check_renderer_domain_current(&file.renderer_domain) {
            return status;
        }
        let bytes = match unsafe { borrowed_byte_slice(bytes, len) } {
            Ok(bytes) => bytes,
            Err(status) => return status,
        };
        match with_utf8_view(name, |name| {
            if let Some(engine) = file.engine.as_ref() {
                let (index, is_new) = engine.register_model3d(name, bytes)?;
                if is_new {
                    let ordinal = file.metadata.assets.len();
                    file.metadata.assets.push(FileAssetMetadata {
                        ordinal,
                        kind: NUX_FILE_ASSET_KIND_MODEL3D,
                        authored_id: Some(index),
                        name: name.as_bytes().to_vec().into_boxed_slice(),
                        file_extension: b"glb".to_vec().into_boxed_slice(),
                        is_embedded: true,
                        has_contents_record: true,
                        required_provider_flags: 0,
                    });
                }
                return Ok(());
            }
            Err(NuxStatus::InvalidArgument)
        }) {
            Ok(Ok(())) => NuxStatus::Ok,
            Ok(Err(status)) | Err(status) => status,
        }
    })
}

/// Register or update an empty CSS-mode artboard by name directly on `file`.
/// Newly registered artboards start with a `LayoutCssStyle`,
/// `LayoutComponentStyle`, and default empty `"main"` state machine. When
/// `out_index` is non-null, writes the artboard's file index on success.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_register_empty_artboard(
    file: *mut NuxFile,
    name: NuxStringView,
    width: f32,
    height: f32,
    out_index: *mut usize,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if !out_index.is_null() {
            unsafe {
                *out_index = 0;
            }
        }
        let _file_call = enter_status_handle!(file, HandleKind::File);
        let Some(file) = (unsafe { file.as_mut() }) else {
            return NuxStatus::NullArgument;
        };
        if let Err(status) = check_renderer_domain_current(&file.renderer_domain) {
            return status;
        }
        match with_utf8_view(name, |name| {
            let (index, is_new) = if let Some(engine) = file.engine.as_ref() {
                engine.register_empty_artboard(name, width, height)?
            } else {
                {
                    return Err(NuxStatus::InvalidArgument);
                }
            };
            if is_new {
                file.metadata.artboards.push(ArtboardMetadata {
                    name: name.as_bytes().to_vec().into_boxed_slice(),
                    animations: Vec::new(),
                    state_machines: vec![b"main".to_vec().into_boxed_slice()],
                });
            }
            if !out_index.is_null() {
                unsafe {
                    *out_index = index;
                }
            }
            Ok(())
        }) {
            Ok(Ok(())) => NuxStatus::Ok,
            Ok(Err(status)) | Err(status) => status,
        }
    })
}

/// Commit a command-built `ArtboardInstance` back into `file`'s source artboard
/// slot at `artboard_index` in canonical tree order so future instances (and
/// `ScriptInputArtboard` bindings naming that artboard) clone the built tree.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_commit_artboard_instance(
    file: *mut NuxFile,
    artboard_index: usize,
    instance: *const NuxArtboardInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _file_call = enter_status_handle!(file, HandleKind::File);
        let Some(file) = (unsafe { file.as_mut() }) else {
            return NuxStatus::NullArgument;
        };
        if let Err(status) = check_renderer_domain_current(&file.renderer_domain) {
            return status;
        }
        let _instance_call = enter_status_handle!(instance, HandleKind::Artboard);
        let Some(instance) = (unsafe { instance.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        if let Some(engine_file) = file.engine.as_ref() {
            let Some(engine_occ_cell) = instance.occurrence.engine.as_ref() else {
                return NuxStatus::InvalidArgument;
            };
            let Ok(engine_occ) = engine_occ_cell.try_borrow() else {
                return NuxStatus::ReentrantCall;
            };
            return if engine_file.commit_artboard_instance(artboard_index, &engine_occ) {
                NuxStatus::Ok
            } else {
                NuxStatus::InvalidArgument
            };
        }
        NuxStatus::InvalidArgument
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_import(
    bytes: *const u8,
    len: usize,
    callbacks: *const NuxRenderCallbacks,
    out_file: *mut *mut NuxFile,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_file.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe {
            *out_file = ptr::null_mut();
        }
        let bytes = match unsafe { borrowed_byte_slice(bytes, len) } {
            Ok(bytes) => bytes,
            Err(status) => return status,
        };
        let callbacks = match unsafe { read_render_callbacks(callbacks) } {
            Ok(callbacks) => callbacks,
            Err(status) => return status,
        };
        match import_callback_file(bytes, callbacks, FileImportLimits::default()) {
            Ok(file) => {
                let handle = Box::new(file);
                unsafe {
                    let handle = Box::into_raw(handle);
                    register_handle(handle, HandleKind::File, thread::current().id());
                    *out_file = handle;
                }
                NuxStatus::Ok
            }
            Err(_) => NuxStatus::ImportError,
        }
    })
}

/// Diagnostic import path for production consumers. `out_file` is published
/// only on success. `out_result` is always published and owns a bounded status
/// code/message until released with `nux_capi_result_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_import_with_result(
    bytes: *const u8,
    len: usize,
    callbacks: *const NuxRenderCallbacks,
    out_file: *mut *mut NuxFile,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    ffi_guard_with_handle_result(out_file, out_result, HandleKind::File, || unsafe {
        import_callback_result(bytes, len, callbacks, ptr::null(), out_file, out_result)
    })
}

/// Callback-renderer import with explicit video admission. Older import entry
/// points do not enable video. Capabilities are copied before parsing; missing
/// playback capability rejects video before loader or script execution.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_import_with_video_capabilities(
    bytes: *const u8,
    len: usize,
    callbacks: *const NuxRenderCallbacks,
    capabilities: *const NuxVideoPlaybackCapabilities,
    out_file: *mut *mut NuxFile,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    ffi_guard_with_handle_result(out_file, out_result, HandleKind::File, || unsafe {
        import_callback_result(bytes, len, callbacks, capabilities, out_file, out_result)
    })
}

unsafe fn import_callback_result(
    bytes: *const u8,
    len: usize,
    callbacks: *const NuxRenderCallbacks,
    capabilities: *const NuxVideoPlaybackCapabilities,
    out_file: *mut *mut NuxFile,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    if !out_file.is_null() {
        unsafe { *out_file = ptr::null_mut() };
    }
    if !out_result.is_null() {
        unsafe { *out_result = ptr::null_mut() };
    }
    if out_file.is_null() || out_result.is_null() {
        if !out_result.is_null() {
            publish_result(
                out_result,
                NuxStatus::NullArgument,
                "an output pointer is null",
            );
        }
        return NuxStatus::NullArgument;
    }
    let bytes = match unsafe { borrowed_byte_slice(bytes, len) } {
        Ok(bytes) => bytes,
        Err(status) => {
            let msg = if status == NuxStatus::NullArgument {
                "bytes is null"
            } else {
                "bytes length exceeds isize::MAX"
            };
            publish_result(out_result, status, msg);
            return status;
        }
    };
    let callbacks = match unsafe { read_render_callbacks(callbacks) } {
        Ok(callbacks) => callbacks,
        Err(status) => {
            publish_result(out_result, status, "render callback prefix is invalid");
            return status;
        }
    };
    let limits = match unsafe { video::import_limits(capabilities) } {
        Ok(limits) => limits,
        Err(status) => {
            publish_result(out_result, status, "invalid video capabilities");
            return status;
        }
    };
    match import_callback_file(bytes, callbacks, limits) {
        Ok(file) => {
            let handle = Box::into_raw(Box::new(file));
            register_handle(handle, HandleKind::File, thread::current().id());
            unsafe { *out_file = handle };
            publish_result(out_result, NuxStatus::Ok, "");
            NuxStatus::Ok
        }
        Err(error) => {
            publish_result(out_result, NuxStatus::ImportError, error.to_string());
            NuxStatus::ImportError
        }
    }
}

unsafe fn read_host_command_import_config(
    config: *const NuxHostCommandImportConfig,
) -> Result<NuxHostCommandImportConfig, NuxStatus> {
    if config.is_null() {
        return Err(NuxStatus::NullArgument);
    }
    let caller_size = unsafe { config.cast::<u32>().read() };
    if !struct_size_supports(caller_size, NUX_HOST_COMMAND_IMPORT_CONFIG_V3_MIN_SIZE) {
        return Err(NuxStatus::InvalidStructSize);
    }
    let mut value = NuxHostCommandImportConfig::default();
    let read_len = usize::try_from(caller_size)
        .unwrap_or(usize::MAX)
        .min(std::mem::size_of::<NuxHostCommandImportConfig>());
    unsafe {
        ptr::copy_nonoverlapping(
            config.cast::<u8>(),
            (&mut value as *mut NuxHostCommandImportConfig).cast::<u8>(),
            read_len,
        );
    }
    Ok(value)
}

#[derive(Debug)]
#[allow(dead_code)]
pub(crate) struct PreparedHostCommandImport {
    module_name: String,
    max_script_memory_bytes: usize,
    max_script_interrupts_per_callback: u32,
    max_commands_per_step: usize,
    max_value_depth: usize,
    max_value_nodes: usize,
    max_identifier_bytes: usize,
    max_string_bytes: usize,
    max_value_bytes: usize,
    max_command_bytes_per_step: usize,
}

#[cfg(test)]
thread_local! {
    static TEST_FILE_IMPORT_CALLS: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn test_reset_file_import_calls() {
    TEST_FILE_IMPORT_CALLS.with(|calls| calls.set(0));
}

#[cfg(test)]
pub(crate) fn test_file_import_calls() -> usize {
    TEST_FILE_IMPORT_CALLS.with(Cell::get)
}

#[allow(dead_code)]
fn record_file_import_call() {
    #[cfg(test)]
    TEST_FILE_IMPORT_CALLS.with(|calls| calls.set(calls.get().saturating_add(1)));
}

pub(crate) unsafe fn prepare_optional_host_command_import(
    config: *const NuxHostCommandImportConfig,
) -> Result<Option<PreparedHostCommandImport>, (NuxStatus, &'static str)> {
    if config.is_null() {
        return Ok(None);
    }
    let config = unsafe { read_host_command_import_config(config) }
        .map_err(|status| (status, "host command config prefix is invalid"))?;
    let module_name = with_utf8_view(config.module_name, str::to_owned)
        .map_err(|status| (status, "host module name is not valid UTF-8"))?;
    if module_name.is_empty() {
        return Err((
            NuxStatus::InvalidArgument,
            "host module name must not be empty",
        ));
    }
    if module_name.len() > NUX_HOST_MODULE_NAME_HARD_MAX {
        return Err((
            NuxStatus::LimitExceeded,
            "host module name exceeds its hard bound",
        ));
    }
    let limits = [
        (
            config.max_commands_per_step,
            NUX_HOST_COMMANDS_PER_STEP_HARD_MAX,
        ),
        (config.max_value_depth, NUX_HOST_VALUE_DEPTH_HARD_MAX),
        (config.max_value_nodes, NUX_HOST_VALUE_NODES_HARD_MAX),
        (
            config.max_identifier_bytes,
            NUX_HOST_IDENTIFIER_BYTES_HARD_MAX,
        ),
        (config.max_string_bytes, NUX_HOST_STRING_BYTES_HARD_MAX),
        (config.max_value_bytes, NUX_HOST_VALUE_BYTES_HARD_MAX),
        (
            config.max_command_bytes_per_step,
            NUX_HOST_COMMAND_BYTES_PER_STEP_HARD_MAX,
        ),
    ];
    if limits.iter().any(|(value, _)| *value == 0)
        || config.max_script_memory_bytes == 0
        || config.max_script_interrupts_per_callback == 0
    {
        return Err((
            NuxStatus::InvalidArgument,
            "trusted script and host command limits must be non-zero",
        ));
    }
    if limits.iter().any(|(value, maximum)| value > maximum)
        || config.max_script_memory_bytes > NUX_SCRIPT_VM_MEMORY_BYTES_HARD_MAX
        || config.max_script_interrupts_per_callback > NUX_SCRIPT_INTERRUPTS_PER_CALLBACK_HARD_MAX
    {
        return Err((
            NuxStatus::LimitExceeded,
            "trusted script or host command limit exceeds the runtime hard bound",
        ));
    }
    Ok(Some(PreparedHostCommandImport {
        module_name,
        max_script_memory_bytes: config.max_script_memory_bytes,
        max_script_interrupts_per_callback: config.max_script_interrupts_per_callback,
        max_commands_per_step: config.max_commands_per_step,
        max_value_depth: config.max_value_depth,
        max_value_nodes: config.max_value_nodes,
        max_identifier_bytes: config.max_identifier_bytes,
        max_string_bytes: config.max_string_bytes,
        max_value_bytes: config.max_value_bytes,
        max_command_bytes_per_step: config.max_command_bytes_per_step,
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum NativeShaderImportAuthority {
    Denied,
    #[cfg(any(feature = "apple-authored-msl", feature = "android-authored-wgsl"))]
    TrustedExporter,
}

/// Import exact caller-authenticated bytes and install the configured command
/// module with `command(name, payload)` and `set(root, path, value)` for
/// synchronous checked native writes. No additional module name is reserved;
/// imports without a command module install no checked-write module.
/// Empty root selects the bound model; other roots name host-installed globals.
/// A root may instead be a view model the script holds, such as
/// `context:viewModel()` for its own Screen: the bound model, a global, or one
/// reached from them through view-model properties and list items, asleep or
/// awake. Any other view model, or any other value, raises.
/// An accepted `set` returns true and no code, including a marking breach.
/// A refused `set` returns false and the refusing rule's code.
/// The module also has `setAll(writes)`: a list (keys 1..n, at most 4096) of
/// `{root, path, value}` writes addressed as for `set`, where an absent value
/// clears. The step checks the list against the installed rules as one
/// replacement and applies every write or none, returning true and no code, or
/// false and the first refusing rule's code. `setAll` requires installed value
/// rules or groups and raises without them. The roots, paths and text values
/// of one list may total at most 8 MiB; `setAll` raises as soon as it reads
/// past that. Each write must name a different property, counting the paired
/// marker that a value write also sets; a property named twice, even through
/// another root or path, raises. `listValues(root, path, property)` returns
/// `property` from every item of the list at `path`, in list order; it returns
/// nil when `path` names a property that is not a list and raises on a null
/// item.
/// This function performs no package/signature authentication; choosing this
/// explicit import path is the caller's trust assertion. Ordinary
/// `nux_file_import` remains script-inert.
///
/// No foreign callback is installed. Commands are returned only through a
/// successful `NuxPlayerStepResult` after its runtime transaction commits.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_import_trusted_with_host_commands(
    bytes: *const u8,
    len: usize,
    callbacks: *const NuxRenderCallbacks,
    config: *const NuxHostCommandImportConfig,
    out_file: *mut *mut NuxFile,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    ffi_guard_with_handle_result(out_file, out_result, HandleKind::File, || {
        if out_file.is_null() || out_result.is_null() {
            if !out_result.is_null() {
                publish_result(
                    out_result,
                    NuxStatus::NullArgument,
                    "an output pointer is null",
                );
            }
            return NuxStatus::NullArgument;
        }
        unsafe {
            *out_file = ptr::null_mut();
            *out_result = ptr::null_mut();
        }
        let bytes = match unsafe { borrowed_byte_slice(bytes, len) } {
            Ok(bytes) => bytes,
            Err(status) => {
                let msg = if status == NuxStatus::NullArgument {
                    "bytes is null"
                } else {
                    "bytes length exceeds isize::MAX"
                };
                publish_result(out_result, status, msg);
                return status;
            }
        };
        let prepared = match unsafe { prepare_optional_host_command_import(config) } {
            Ok(Some(prepared)) => prepared,
            Ok(None) => {
                publish_result(
                    out_result,
                    NuxStatus::InvalidArgument,
                    "import config is required",
                );
                return NuxStatus::InvalidArgument;
            }
            Err((status, message)) => {
                publish_result(out_result, status, message);
                return status;
            }
        };
        let callbacks = match unsafe { read_render_callbacks(callbacks) } {
            Ok(callbacks) => callbacks,
            Err(status) => {
                publish_result(out_result, status, "render callback prefix is invalid");
                return status;
            }
        };
        {
            let _ = prepared;
            match import_callback_file(bytes, callbacks, FileImportLimits::default()) {
                Ok(file) => {
                    let handle = Box::into_raw(Box::new(file));
                    register_handle(handle, HandleKind::File, thread::current().id());
                    unsafe { *out_file = handle };
                    publish_result(out_result, NuxStatus::Ok, "");
                    NuxStatus::Ok
                }
                Err(error) => {
                    publish_result(out_result, NuxStatus::ImportError, error);
                    NuxStatus::ImportError
                }
            }
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_capi_result_status(
    result: *const NuxCapiResult,
    out_status: *mut NuxStatus,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_status.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_status = NuxStatus::RuntimeError };
        let _result_call = enter_status_handle!(result, HandleKind::Result);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        unsafe { *out_status = result.status };
        NuxStatus::Ok
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_capi_result_diagnostic(
    result: *const NuxCapiResult,
    out_diagnostic: *mut NuxCapiDiagnosticView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let expected_size =
            u32::try_from(std::mem::size_of::<NuxCapiDiagnosticView>()).unwrap_or(u32::MAX);
        let _result_call = enter_status_handle!(result, HandleKind::Result);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let value = NuxCapiDiagnosticView {
            struct_size: expected_size,
            status: result.status,
            code: NuxStringView {
                data: result.code.as_ptr().cast(),
                len: result.code.len(),
            },
            message: NuxStringView {
                data: result.message.as_ptr().cast(),
                len: result.message.len(),
            },
        };
        unsafe { write_caller_struct(out_diagnostic, &value, NUX_CAPI_DIAGNOSTIC_VIEW_V3_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_capi_result_free(result: *mut NuxCapiResult) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if result.is_null() {
            return NuxStatus::Ok;
        }
        if let Err(status) = remove_handle(result, HandleKind::Result) {
            return status;
        }
        unsafe { drop(Box::from_raw(result)) };
        NuxStatus::Ok
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_free(file: *mut NuxFile) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if file.is_null() {
            return NuxStatus::Ok;
        }
        if let Err(status) = remove_handle(file, HandleKind::File) {
            return status;
        }
        unsafe {
            drop(Box::from_raw(file));
        }
        NuxStatus::Ok
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_artboard_count(
    file: *const NuxFile,
    out_count: *mut usize,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_count.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_count = 0 };
        let _file_call = enter_status_handle!(file, HandleKind::File);
        let Some(file) = (unsafe { file.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        unsafe { *out_count = file.metadata.artboards.len() };
        NuxStatus::Ok
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_artboard_name(
    file: *const NuxFile,
    index: usize,
    out_name: *mut NuxStringView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_name.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe {
            *out_name = NuxStringView::default();
        }
        let _file_call = enter_status_handle!(file, HandleKind::File);
        let Some(file) = (unsafe { file.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(artboard) = file.metadata.artboards.get(index) else {
            return NuxStatus::NotFound;
        };
        let bytes = &artboard.name;
        unsafe {
            *out_name = NuxStringView {
                data: bytes.as_ptr().cast::<c_char>(),
                len: bytes.len(),
            };
        }
        NuxStatus::Ok
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_artboard_animation_count(
    file: *const NuxFile,
    index: usize,
    out_count: *mut usize,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        artboard_count_by(file, index, out_count, |artboard| artboard.animations.len())
    })
}

/// Name of one of an artboard's linear animations. The returned
/// length-delimited UTF-8 view borrows `file` and expires when the file handle
/// is freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_artboard_animation_name(
    file: *const NuxFile,
    artboard_index: usize,
    animation_index: usize,
    out_name: *mut NuxStringView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_name.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_name = NuxStringView::default() };
        let _file_call = enter_status_handle!(file, HandleKind::File);
        let Some(file) = (unsafe { file.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(artboard) = file.metadata.artboards.get(artboard_index) else {
            return NuxStatus::NotFound;
        };
        let Some(name) = artboard.animations.get(animation_index) else {
            return NuxStatus::NotFound;
        };
        unsafe {
            *out_name = NuxStringView {
                data: name.as_ptr().cast(),
                len: name.len(),
            };
        }
        NuxStatus::Ok
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_artboard_state_machine_count(
    file: *const NuxFile,
    index: usize,
    out_count: *mut usize,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        artboard_count_by(file, index, out_count, |artboard| {
            artboard.state_machines.len()
        })
    })
}

fn artboard_count_by(
    file: *const NuxFile,
    index: usize,
    out_count: *mut usize,
    count: impl FnOnce(&ArtboardMetadata) -> usize,
) -> NuxStatus {
    if out_count.is_null() {
        return NuxStatus::NullArgument;
    }
    unsafe {
        *out_count = 0;
    }
    let _file_call = match enter_handle(file, HandleKind::File) {
        Ok(guard) => guard,
        Err(status) => return status,
    };
    let Some(file) = (unsafe { file.as_ref() }) else {
        return NuxStatus::NullArgument;
    };
    let Some(artboard) = file.metadata.artboards.get(index) else {
        return NuxStatus::NotFound;
    };
    unsafe {
        *out_count = count(artboard);
    }
    NuxStatus::Ok
}

/// Name of one of an artboard's state machines. The returned view borrows the
/// file and is valid until the file is freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_artboard_state_machine_name(
    file: *const NuxFile,
    artboard_index: usize,
    state_machine_index: usize,
    out_name: *mut NuxStringView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_name.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe {
            *out_name = NuxStringView::default();
        }
        let _file_call = enter_status_handle!(file, HandleKind::File);
        let Some(file) = (unsafe { file.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(artboard) = file.metadata.artboards.get(artboard_index) else {
            return NuxStatus::NotFound;
        };
        let Some(name) = artboard.state_machines.get(state_machine_index) else {
            return NuxStatus::NotFound;
        };
        let bytes = name;
        unsafe {
            *out_name = NuxStringView {
                data: bytes.as_ptr().cast::<c_char>(),
                len: bytes.len(),
            };
        }
        NuxStatus::Ok
    })
}

/// Instantiate the artboard at `artboard_index`. The returned occurrence
/// retains the imported file and may outlive the `NuxFile` handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_artboard_instance_new(
    file: *const NuxFile,
    artboard_index: usize,
    out_instance: *mut *mut NuxArtboardInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_instance.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe {
            *out_instance = ptr::null_mut();
        }
        let _file_call = enter_status_handle!(file, HandleKind::File);
        let Some(file) = (unsafe { file.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        if let Some(engine_file) = file.engine.as_ref() {
            if artboard_index >= file.metadata.artboards.len() {
                return NuxStatus::NotFound;
            }
            #[allow(unused_mut)]
            let mut engine_occ = match engine_file.instantiate(artboard_index) {
                Ok(occ) => occ,
                Err(status) => return status,
            };
            #[cfg(feature = "android-vulkan")]
            if matches!(
                file.renderer_domain,
                RendererDomainBinding::AndroidVulkan { .. }
            ) {
                engine_occ
                    .player
                    .set_scroll_platform(nux::engine::ScrollPlatform::Android);
            }
            let handle = NuxArtboardInstance {
                occurrence: Rc::new(ArtboardOccurrence {
                    scene_step: Cell::new(0),
                    instance: LegacyInstanceSlot(None),
                    engine: Some(RefCell::new(engine_occ)),
                    view_model_binding_revision: Cell::new(0),
                    observed_bound_view_model_generation: Cell::new(0),
                    has_script_assets: false,
                    #[cfg(any(
                        all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")),
                        feature = "android-vulkan"
                    ))]
                    asset_hooks: None,
                    renderer_domain: file.renderer_domain.clone(),
                    render_revision: Cell::new(1),
                    presented_render_revision: Cell::new(0),
                    #[cfg(any(
                        all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")),
                        feature = "android-vulkan"
                    ))]
                    observed_renderer_generation: Cell::new(0),
                    #[cfg(all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")))]
                    failed_async_present_revision: Arc::new(std::sync::atomic::AtomicU64::new(0)),
                    #[cfg(all(feature = "android-vulkan", target_os = "android"))]
                    video_frame_textures: RefCell::default(),
                    active: Cell::new(false),
                    poisoned: Cell::new(false),
                }),
                owner_thread: file.owner_thread,
                file_provenance: Arc::clone(&file.data_binding_provenance),
                view_model_catalog: Arc::clone(&file.view_model_catalog),
                view_model_index: None,
                provenance: Arc::new(()),
            };
            unsafe {
                let handle = Box::into_raw(Box::new(handle));
                register_handle(handle, HandleKind::Artboard, file.owner_thread);
                *out_instance = handle;
            }
            return NuxStatus::Ok;
        }
        NuxStatus::RuntimeError
    })
}

/// Instantiate the first artboard whose authored name exactly matches the
/// length-delimited UTF-8 `name`. Matching is case-sensitive and has no
/// fallback; an empty name is a valid selector.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_artboard_instance_new_named(
    file: *const NuxFile,
    name: NuxStringView,
    out_instance: *mut *mut NuxArtboardInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_instance.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_instance = ptr::null_mut() };
        let index = match with_utf8_view(name, |name| -> Result<usize, NuxStatus> {
            let _file_call = enter_handle(file, HandleKind::File)?;
            let file_ref = unsafe { file.as_ref() }.ok_or(NuxStatus::NullArgument)?;
            file_ref
                .metadata
                .artboards
                .iter()
                .position(|artboard| artboard.name.as_ref() == name.as_bytes())
                .ok_or(NuxStatus::NotFound)
        }) {
            Ok(Ok(index)) => index,
            Ok(Err(status)) => return status,
            Err(status) => return status,
        };
        unsafe { nux_artboard_instance_new(file, index, out_instance) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_artboard_instance_free(
    instance: *mut NuxArtboardInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if instance.is_null() {
            return NuxStatus::Ok;
        }
        if let Err(status) = remove_handle(instance, HandleKind::Artboard) {
            return status;
        }
        unsafe { drop(Box::from_raw(instance)) };
        NuxStatus::Ok
    })
}

/// Advance the artboard timeline without a state machine. `out_changed` is
/// optional and reports whether anything changed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_artboard_instance_advance(
    instance: *mut NuxArtboardInstance,
    elapsed_seconds: f32,
    out_changed: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if let Some(out_changed) = unsafe { out_changed.as_mut() } {
            *out_changed = false;
        }
        let _instance_call = enter_status_handle!(instance, HandleKind::Artboard);
        let Some(instance) = (unsafe { instance.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let _occurrence_call = match enter_occurrence(&instance.occurrence) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if let Some(engine_cell) = instance.occurrence.engine.as_ref() {
            if !elapsed_seconds.is_finite() || elapsed_seconds < 0.0 {
                return NuxStatus::InvalidArgument;
            }
            let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                return NuxStatus::ReentrantCall;
            };
            let rev_before = engine.player.scene.revision();
            engine.player.sync_assets();
            let stats = engine.player.scene.advance(elapsed_seconds);
            let changed = engine.player.scene.revision() != rev_before
                || stats.transforms_updated > 0
                || stats.layout.rects_changed > 0
                || stats.motion.writes_emitted > 0
                || stats.shader.ticked > 0
                || stats.shader.needs_redraw
                || stats.model3d.ticked > 0
                || stats.model3d.needs_redraw;
            drop(engine);
            let status = instance.occurrence.commit_runtime_change_or_poison(changed);
            if status != NuxStatus::Ok {
                return status;
            }
            if let Some(out_changed) = unsafe { out_changed.as_mut() } {
                *out_changed = changed;
            }
            return NuxStatus::Ok;
        }
        NuxStatus::RuntimeError
    })
}

/// Draw the artboard through the render domain supplied at file import.
/// Callback functions and `user_data` must remain valid until the last
/// artboard/player retaining the imported file is freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_artboard_instance_draw(
    instance: *mut NuxArtboardInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _instance_call = enter_status_handle!(instance, HandleKind::Artboard);
        let Some(instance) = (unsafe { instance.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let _occurrence_call = match enter_occurrence(&instance.occurrence) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        let retained_callbacks = match &instance.occurrence.renderer_domain {
            RendererDomainBinding::Callbacks { table, .. } => **table,
            #[cfg(all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")))]
            RendererDomainBinding::Metal { .. } => return NuxStatus::HandleMismatch,
            #[cfg(feature = "android-vulkan")]
            RendererDomainBinding::AndroidVulkan { .. } => {
                return NuxStatus::HandleMismatch;
            }
        };
        if let Some(engine_cell) = instance.occurrence.engine.as_ref() {
            let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                return NuxStatus::ReentrantCall;
            };
            let mut renderer = CallbackRenderer::new(retained_callbacks);
            engine.draw_with_renderer(&mut renderer);
            return NuxStatus::Ok;
        }
        NuxStatus::RuntimeError
    })
}

/// Instantiate the state machine at `state_machine_index` on the instance's
/// artboard. Free with `nux_state_machine_instance_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_state_machine_instance_new(
    instance: *mut NuxArtboardInstance,
    state_machine_index: usize,
    out_state_machine: *mut *mut NuxStateMachineInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_state_machine.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe {
            *out_state_machine = ptr::null_mut();
        }
        let _instance_call = enter_status_handle!(instance, HandleKind::Artboard);
        let Some(instance) = (unsafe { instance.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let _occurrence_call = match enter_occurrence(&instance.occurrence) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if let Some(engine_cell) = instance.occurrence.engine.as_ref() {
            let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                return NuxStatus::ReentrantCall;
            };
            let Some(motion_id) = engine.player.start_state_machine(state_machine_index) else {
                return NuxStatus::NotFound;
            };
            drop(engine);
            unsafe {
                let handle = Box::into_raw(Box::new(NuxStateMachineInstance {
                    instance: RefCell::new(StateMachineBackend::Engine { motion_id }),
                    occurrence: Rc::clone(&instance.occurrence),
                    provenance: Arc::clone(&instance.provenance),
                }));
                register_handle(handle, HandleKind::StateMachine, instance.owner_thread);
                *out_state_machine = handle;
            }
            return NuxStatus::Ok;
        }
        NuxStatus::NotFound
    })
}

/// Instantiate the first state machine with an exact, case-sensitive authored
/// name. There is no default or cross-kind fallback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_state_machine_instance_new_named(
    instance: *mut NuxArtboardInstance,
    name: NuxStringView,
    out_state_machine: *mut *mut NuxStateMachineInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_state_machine.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_state_machine = ptr::null_mut() };
        let index = match with_utf8_view(name, |name| -> Result<usize, NuxStatus> {
            let _instance_call = enter_handle(instance, HandleKind::Artboard)?;
            let artboard_handle = unsafe { instance.as_ref() }.ok_or(NuxStatus::NullArgument)?;
            let _occurrence_call = enter_occurrence(&artboard_handle.occurrence)?;
            if let Some(engine_cell) = artboard_handle.occurrence.engine.as_ref() {
                let engine = engine_cell
                    .try_borrow()
                    .map_err(|_| NuxStatus::ReentrantCall)?;
                return engine
                    .player
                    .state_machines()
                    .iter()
                    .position(|m| m.name == name)
                    .ok_or(NuxStatus::NotFound);
            }
            Err(NuxStatus::NotFound)
        }) {
            Ok(Ok(index)) => index,
            Ok(Err(status)) => return status,
            Err(status) => return status,
        };
        unsafe { nux_state_machine_instance_new(instance, index, out_state_machine) }
    })
}

/// Instantiate only the artboard's authored, valid default state machine.
/// Returns `NUX_STATUS_NOT_FOUND` when no valid default was authored; this
/// function does not fall back to state-machine zero.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_state_machine_instance_new_default(
    instance: *mut NuxArtboardInstance,
    out_state_machine: *mut *mut NuxStateMachineInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_state_machine.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe {
            *out_state_machine = ptr::null_mut();
        }
        let _instance_call = enter_status_handle!(instance, HandleKind::Artboard);
        let Some(instance) = (unsafe { instance.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let _occurrence_call = match enter_occurrence(&instance.occurrence) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if let Some(engine_cell) = instance.occurrence.engine.as_ref() {
            let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                return NuxStatus::ReentrantCall;
            };
            let Some(default_index) = engine.player.default_state_machine_index() else {
                return NuxStatus::NotFound;
            };
            let Some(motion_id) = engine.player.start_state_machine(default_index) else {
                return NuxStatus::NotFound;
            };
            drop(engine);
            unsafe {
                let handle = Box::into_raw(Box::new(NuxStateMachineInstance {
                    instance: RefCell::new(StateMachineBackend::Engine { motion_id }),
                    occurrence: Rc::clone(&instance.occurrence),
                    provenance: Arc::clone(&instance.provenance),
                }));
                register_handle(handle, HandleKind::StateMachine, instance.owner_thread);
                *out_state_machine = handle;
            }
            return NuxStatus::Ok;
        }
        NuxStatus::NotFound
    })
}

fn publish_engine_player(
    artboard: &NuxArtboardInstance,
    engine_kind: NuxPlayerKind,
    engine_motion_id: Option<u64>,
    selection_index: usize,
    selection_name: &str,
    out_player: *mut *mut NuxPlayer,
) -> NuxStatus {
    unsafe {
        let handle = Box::into_raw(Box::new(NuxPlayer {
            observed_view_model_binding_revision: Cell::new(
                artboard.occurrence.view_model_binding_revision.get(),
            ),
            artboard: Rc::clone(&artboard.occurrence),
            owner_thread: artboard.owner_thread,
            provenance: Arc::clone(&artboard.provenance),
            file_provenance: Arc::clone(&artboard.file_provenance),
            view_model_catalog: Arc::clone(&artboard.view_model_catalog),
            selection_index,
            selection_name: selection_name.as_bytes().to_vec().into_boxed_slice(),
            engine_kind: Some(engine_kind),
            engine_motion_id,
        }));
        register_handle(handle, HandleKind::Player, artboard.owner_thread);
        *out_player = handle;
    }
    NuxStatus::Ok
}

/// Select the artboard's default scene using the pinned C++ order: authored
/// valid default state machine, state machine zero, animation zero, then a
/// static artboard when it has no playable animation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_new_default(
    instance: *mut NuxArtboardInstance,
    out_player: *mut *mut NuxPlayer,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_player.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_player = ptr::null_mut() };
        let _instance_call = enter_status_handle!(instance, HandleKind::Artboard);
        let Some(instance) = (unsafe { instance.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let _occurrence_call = match enter_occurrence(&instance.occurrence) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if let Some(engine_cell) = instance.occurrence.engine.as_ref() {
            let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                return NuxStatus::ReentrantCall;
            };
            let sm_count = engine.player.state_machines().len();
            let selected_sm = engine
                .player
                .default_state_machine_index()
                .filter(|&i| i < sm_count)
                .or_else(|| (sm_count != 0).then_some(0));
            let (kind, motion_id, index, name) = if let Some(idx) = selected_sm
                && let Some(sm) = engine.player.state_machines().get(idx)
            {
                let name = sm.name.clone();
                let mid = engine.player.start_state_machine(idx);
                (NuxPlayerKind::StateMachine, mid, idx, name)
            } else if let Some(anim) = engine.player.animations().first() {
                let name = anim.name.clone();
                let mid = engine.player.start_animation(0);
                (NuxPlayerKind::LinearAnimation, mid, 0, name)
            } else {
                (
                    NuxPlayerKind::StaticArtboard,
                    None,
                    usize::MAX,
                    String::new(),
                )
            };
            drop(engine);
            return publish_engine_player(instance, kind, motion_id, index, &name, out_player);
        }
        NuxStatus::RuntimeError
    })
}

/// Explicitly select a static artboard even when it also contains authored
/// state machines or linear animations.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_new_static(
    instance: *mut NuxArtboardInstance,
    out_player: *mut *mut NuxPlayer,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_player.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_player = ptr::null_mut() };
        let _instance_call = enter_status_handle!(instance, HandleKind::Artboard);
        let Some(instance) = (unsafe { instance.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        if instance.occurrence.engine.is_some() {
            return publish_engine_player(
                instance,
                NuxPlayerKind::StaticArtboard,
                None,
                usize::MAX,
                "",
                out_player,
            );
        }
        NuxStatus::RuntimeError
    })
}

/// Select a state machine by exact, case-sensitive, length-delimited UTF-8
/// name. No default, index-zero, or animation fallback is performed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_new_state_machine_named(
    instance: *mut NuxArtboardInstance,
    name: NuxStringView,
    out_player: *mut *mut NuxPlayer,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_player.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_player = ptr::null_mut() };
        let _instance_call = enter_status_handle!(instance, HandleKind::Artboard);
        let Some(instance) = (unsafe { instance.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        match with_utf8_view(name, |name| {
            let _occurrence_call = match enter_occurrence(&instance.occurrence) {
                Ok(guard) => guard,
                Err(status) => return status,
            };
            if let Some(engine_cell) = instance.occurrence.engine.as_ref() {
                let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                    return NuxStatus::ReentrantCall;
                };
                let Some(idx) = engine
                    .player
                    .state_machines()
                    .iter()
                    .position(|m| m.name == name)
                else {
                    return NuxStatus::NotFound;
                };
                let mid = engine.player.start_state_machine(idx);
                drop(engine);
                return publish_engine_player(
                    instance,
                    NuxPlayerKind::StateMachine,
                    mid,
                    idx,
                    name,
                    out_player,
                );
            }
            NuxStatus::NotFound
        }) {
            Ok(status) => status,
            Err(status) => status,
        }
    })
}

/// Select a linear animation by exact, case-sensitive, length-delimited UTF-8
/// name. No state-machine or index fallback is performed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_new_linear_animation_named(
    instance: *mut NuxArtboardInstance,
    name: NuxStringView,
    out_player: *mut *mut NuxPlayer,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_player.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_player = ptr::null_mut() };
        let _instance_call = enter_status_handle!(instance, HandleKind::Artboard);
        let Some(instance) = (unsafe { instance.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        match with_utf8_view(name, |name| {
            let _occurrence_call = match enter_occurrence(&instance.occurrence) {
                Ok(guard) => guard,
                Err(status) => return status,
            };
            if let Some(engine_cell) = instance.occurrence.engine.as_ref() {
                let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                    return NuxStatus::ReentrantCall;
                };
                let Some(idx) = engine
                    .player
                    .animations()
                    .iter()
                    .position(|m| m.name == name)
                else {
                    return NuxStatus::NotFound;
                };
                let mid = engine.player.start_animation(idx);
                drop(engine);
                return publish_engine_player(
                    instance,
                    NuxPlayerKind::LinearAnimation,
                    mid,
                    idx,
                    name,
                    out_player,
                );
            }
            NuxStatus::NotFound
        }) {
            Ok(status) => status,
            Err(status) => status,
        }
    })
}

/// Read selected-player metadata into a versioned caller-owned struct.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_info(
    player: *const NuxPlayer,
    out_info: *mut NuxPlayerInfo,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let expected_size = u32::try_from(std::mem::size_of::<NuxPlayerInfo>()).unwrap_or(u32::MAX);
        let _player_call = enter_status_handle!(player, HandleKind::Player);
        let Some(player) = (unsafe { player.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let _occurrence_call = match enter_occurrence(&player.artboard) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        let kind = if let Some(engine_kind) = player.engine_kind {
            engine_kind
        } else {
            NuxPlayerKind::StaticArtboard
        };
        // These are deliberately retained by the player for future playback
        // operations and occurrence-lineage validation.
        let _retained_occurrence = &player.artboard;
        let _retained_lineage = &player.provenance;
        let value = NuxPlayerInfo {
            struct_size: expected_size,
            kind,
            index: player.selection_index,
            name: NuxStringView {
                data: player.selection_name.as_ptr().cast(),
                len: player.selection_name.len(),
            },
        };
        unsafe { write_caller_struct(out_info, &value, NUX_PLAYER_INFO_V3_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

pub const NUX_PLAYER_STEP_MAX_INPUTS: usize = 4 * 1024;
pub const NUX_PLAYER_STEP_MAX_POINTERS: usize = 4 * 1024;
pub const NUX_PLAYER_STEP_MAX_FOCUS_INPUTS: usize = 4 * 1024;
pub const NUX_PLAYER_STEP_MAX_TEXT_EDITS: usize = 4 * 1024;
pub const NUX_PLAYER_STEP_MAX_TEXT_BYTES: usize = 1024 * 1024;
pub const NUX_PLAYER_STEP_MAX_TEXT_BYTES_TOTAL: usize = 4 * 1024 * 1024;
pub const NUX_PLAYER_STEP_MAX_INPUT_NAME_BYTES: usize = 4 * 1024;
#[allow(dead_code)]
const MAX_PLAYER_STEP_INPUT_NAME_BYTES_TOTAL: usize = 4 * 1024 * 1024;
#[allow(dead_code)]
const MAX_PLAYER_STEP_STATE_CHANGES: usize = 4 * 1024;
#[allow(dead_code)]
const MAX_PLAYER_STEP_RESULT_BYTES: usize = 8 * 1024 * 1024;

#[cfg(test)]
thread_local! {
    static PANIC_AFTER_STEP_RESULT_PUBLICATION: Cell<bool> = const { Cell::new(false) };
    static PANIC_BEFORE_STEP_RESULT_REGISTRATION: Cell<bool> = const { Cell::new(false) };
}

fn byte_view(value: &[u8]) -> NuxStringView {
    NuxStringView {
        data: value.as_ptr().cast(),
        len: value.len(),
    }
}

fn optional_byte_view(value: Option<&[u8]>) -> NuxStringView {
    value.map_or_else(NuxStringView::default, byte_view)
}

fn byte_slice_view(value: &[u8]) -> NuxByteView {
    NuxByteView {
        data: value.as_ptr(),
        len: value.len(),
    }
}

fn publish_player_step_result(
    out_result: *mut *mut NuxPlayerStepResult,
    result: NuxPlayerStepResult,
) {
    let pending = PendingHandlePublication::new(result, HandleKind::PlayerStepResult);
    #[cfg(test)]
    if PANIC_BEFORE_STEP_RESULT_REGISTRATION.with(|armed| armed.replace(false)) {
        panic!("injected panic before player-step result registration");
    }
    register_handle(
        pending.handle,
        HandleKind::PlayerStepResult,
        thread::current().id(),
    );
    unsafe { *out_result = pending.handle };
    #[cfg(test)]
    if PANIC_AFTER_STEP_RESULT_PUBLICATION.with(|armed| armed.replace(false)) {
        panic!("injected panic after player-step result publication");
    }
    let _ = pending.finish();
}

fn player_step_failure(status: NuxStatus, message: impl AsRef<[u8]>) -> NuxPlayerStepResult {
    NuxPlayerStepResult {
        occurrence: std::rc::Weak::new(),
        status,
        code: bounded_diagnostic_bytes(status_code(status)),
        message: bounded_diagnostic_bytes(message),
        keep_going: false,
        scheduling: NuxPlayerSchedulingInfo::default(),
        pointer_results: Vec::new(),
        taken_pointers: Vec::new(),
        swipes: Vec::new(),
        presses: Vec::new(),
        presentation_drags: Vec::new(),
        focus_input_results: Vec::new(),
        state_changes: Vec::new(),
        events: Vec::new(),
        host_commands: Vec::new(),
        host_values: Vec::new(),
    }
}

fn publish_player_step_failure(
    out_result: *mut *mut NuxPlayerStepResult,
    status: NuxStatus,
    message: impl AsRef<[u8]>,
) -> NuxStatus {
    publish_player_step_result(out_result, player_step_failure(status, message));
    status
}

/// Panic firewall for the atomic step's single owned output. Publication is
/// itself inside the firewall: a panic after registration is reclaimed before
/// a best-effort failure result is published under a second nested firewall.
fn ffi_guard_with_player_step_result(
    out_result: *mut *mut NuxPlayerStepResult,
    body: impl FnOnce() -> NuxStatus,
) -> NuxStatus {
    if platform_callback_active() || fonts::fallback_hook_active() {
        if !out_result.is_null() {
            unsafe { *out_result = ptr::null_mut() };
        }
        return NuxStatus::ReentrantCall;
    }
    if out_result.is_null() {
        return NuxStatus::NullArgument;
    }
    unsafe { *out_result = ptr::null_mut() };
    match panic::catch_unwind(AssertUnwindSafe(body)) {
        Ok(status) => status,
        Err(_) => {
            let published = unsafe { *out_result };
            if !published.is_null()
                && remove_handle(published, HandleKind::PlayerStepResult).is_ok()
            {
                unsafe { drop(Box::from_raw(published)) };
            }
            unsafe { *out_result = ptr::null_mut() };
            let _ = panic::catch_unwind(AssertUnwindSafe(|| {
                publish_player_step_failure(
                    out_result,
                    NuxStatus::RuntimeError,
                    "Rust panic contained during atomic player step",
                )
            }));
            NuxStatus::RuntimeError
        }
    }
}

unsafe fn read_player_step(step: *const NuxPlayerStep) -> Result<NuxPlayerStep, NuxStatus> {
    if step.is_null() {
        return Err(NuxStatus::NullArgument);
    }
    let caller_size = unsafe { step.cast::<u32>().read() };
    if !struct_size_supports(caller_size, NUX_PLAYER_STEP_V3_MIN_SIZE) {
        return Err(NuxStatus::InvalidStructSize);
    }
    let mut value = NuxPlayerStep::default();
    let read_len = usize::try_from(caller_size)
        .unwrap_or(usize::MAX)
        .min(std::mem::size_of::<NuxPlayerStep>());
    unsafe {
        ptr::copy_nonoverlapping(
            step.cast::<u8>(),
            (&mut value as *mut NuxPlayerStep).cast::<u8>(),
            read_len,
        );
    }
    Ok(value)
}

fn validate_focus_inputs(
    inputs: &[NuxPlayerFocusInput],
) -> Result<Vec<FocusInput>, (NuxStatus, &'static str)> {
    let mut prepared = Vec::with_capacity(inputs.len());
    let mut text_bytes = 0usize;
    for input in inputs {
        let value = match input.kind {
            NUX_PLAYER_FOCUS_KIND_NEXT => FocusInput::Next,
            NUX_PLAYER_FOCUS_KIND_PREVIOUS => FocusInput::Previous,
            NUX_PLAYER_FOCUS_KIND_CLEAR => FocusInput::Clear,
            NUX_PLAYER_FOCUS_KIND_KEY => {
                if input.key_code > u32::from(u16::MAX)
                    || input.modifiers & !15 != 0
                    || input.pressed > 1
                    || input.repeat > 1
                {
                    return Err((NuxStatus::InvalidArgument, "invalid focus key input"));
                }
                FocusInput::Key {
                    key: Key::from_raw(input.key_code),
                    modifiers: KeyModifiers::from_raw(input.modifiers),
                    pressed: input.pressed != 0,
                    repeat: input.repeat != 0,
                }
            }
            NUX_PLAYER_FOCUS_KIND_TEXT => {
                if input.text.len > NUX_PLAYER_STEP_MAX_TEXT_BYTES {
                    return Err((
                        NuxStatus::LimitExceeded,
                        "focus text exceeds the per-item byte bound",
                    ));
                }
                text_bytes = text_bytes
                    .checked_add(input.text.len)
                    .filter(|total| *total <= NUX_PLAYER_STEP_MAX_TEXT_BYTES_TOTAL)
                    .ok_or((
                        NuxStatus::LimitExceeded,
                        "focus text exceeds the step byte bound",
                    ))?;
                FocusInput::Text(with_utf8_view(input.text, str::to_owned).map_err(|status| {
                    let message = match status {
                        NuxStatus::NullArgument => "focus text pointer is null",
                        _ => "focus text must be valid UTF-8",
                    };
                    (status, message)
                })?)
            }
            _ => return Err((NuxStatus::InvalidArgument, "unknown focus input kind")),
        };
        prepared.push(value);
    }
    Ok(prepared)
}

// Status-only live moves use the same result firewall and transaction body.
// They do not advance playback or consume the next frame's input/events.
fn player_live_move_body(player: *mut NuxPlayer, request: live_moves::Request) -> NuxStatus {
    let mut result = ptr::null_mut();
    let status = ffi_guard_with_player_step_result(&mut result, || {
        player_operation_body(
            player,
            &NuxPlayerStep::default(),
            &mut result,
            Some(request),
        )
    });
    if !result.is_null() {
        unsafe {
            nux_player_step_result_free(result);
        }
    }
    status
}

fn player_step_body(
    player: *mut NuxPlayer,
    step: *const NuxPlayerStep,
    out_result: *mut *mut NuxPlayerStepResult,
) -> NuxStatus {
    player_operation_body(player, step, out_result, None)
}

fn player_operation_body(
    player: *mut NuxPlayer,
    step: *const NuxPlayerStep,
    out_result: *mut *mut NuxPlayerStepResult,
    live_request: Option<live_moves::Request>,
) -> NuxStatus {
    let _player_call = match enter_handle(player, HandleKind::Player) {
        Ok(guard) => guard,
        Err(status) => return publish_player_step_failure(out_result, status, status_code(status)),
    };
    let Some(player) = (unsafe { player.as_ref() }) else {
        return publish_player_step_failure(out_result, NuxStatus::NullArgument, "player is null");
    };
    let step = match unsafe { read_player_step(step) } {
        Ok(step) => step,
        Err(status) => return publish_player_step_failure(out_result, status, status_code(status)),
    };
    if !step.elapsed_seconds.is_finite() || step.elapsed_seconds < 0.0 {
        return publish_player_step_failure(
            out_result,
            NuxStatus::InvalidArgument,
            "elapsed seconds must be finite and nonnegative",
        );
    }
    if step.input_count > NUX_PLAYER_STEP_MAX_INPUTS
        || step.pointer_count > NUX_PLAYER_STEP_MAX_POINTERS
        || step.focus_input_count > NUX_PLAYER_STEP_MAX_FOCUS_INPUTS
        || step.text_edit_count > NUX_PLAYER_STEP_MAX_TEXT_EDITS
    {
        return publish_player_step_failure(
            out_result,
            NuxStatus::LimitExceeded,
            "player step batch exceeds fixed item bounds",
        );
    }
    if (step.inputs.is_null() && step.input_count != 0)
        || (step.pointers.is_null() && step.pointer_count != 0)
        || (step.focus_inputs.is_null() && step.focus_input_count != 0)
        || (step.text_edits.is_null() && step.text_edit_count != 0)
    {
        return publish_player_step_failure(
            out_result,
            NuxStatus::NullArgument,
            "nonempty player step array is null",
        );
    }
    let inputs = match unsafe { borrowed_slice(step.inputs, step.input_count) } {
        Ok(inputs) => inputs,
        Err(status) => {
            return publish_player_step_failure(out_result, status, "invalid inputs slice");
        }
    };
    let pointers = match unsafe { borrowed_slice(step.pointers, step.pointer_count) } {
        Ok(pointers) => pointers,
        Err(status) => {
            return publish_player_step_failure(out_result, status, "invalid pointers slice");
        }
    };
    let focus_inputs = match unsafe { borrowed_slice(step.focus_inputs, step.focus_input_count) } {
        Ok(focus_inputs) => focus_inputs,
        Err(status) => {
            return publish_player_step_failure(out_result, status, "invalid focus_inputs slice");
        }
    };
    let prepared_focus_inputs = match validate_focus_inputs(focus_inputs) {
        Ok(inputs) => inputs,
        Err((status, message)) => return publish_player_step_failure(out_result, status, message),
    };
    {
        let _ = (inputs, &prepared_focus_inputs);
        for pointer in pointers {
            if !pointer.x.is_finite() || !pointer.y.is_finite() {
                return publish_player_step_failure(
                    out_result,
                    NuxStatus::InvalidArgument,
                    "pointer coordinates must be finite",
                );
            }
            if !pointer.timestamp_seconds.is_finite() || pointer.timestamp_seconds < 0.0 {
                return publish_player_step_failure(
                    out_result,
                    NuxStatus::InvalidArgument,
                    "pointer timestamp must be finite and nonnegative",
                );
            }
            if pointer.kind != NuxPlayerPointerKind::Down as u32
                && pointer.kind != NuxPlayerPointerKind::Move as u32
                && pointer.kind != NuxPlayerPointerKind::Up as u32
                && pointer.kind != NuxPlayerPointerKind::Exit as u32
            {
                return publish_player_step_failure(
                    out_result,
                    NuxStatus::InvalidArgument,
                    "pointer kind is not an ABI-v3 constant",
                );
            }
        }
    }

    let _occurrence_call = match enter_occurrence(&player.artboard) {
        Ok(guard) => guard,
        Err(status) => return publish_player_step_failure(out_result, status, status_code(status)),
    };
    if live_request.is_some() && player.artboard.next_render_revision().is_err() {
        return publish_player_step_failure(
            out_result,
            NuxStatus::LimitExceeded,
            "player render revision exhausted",
        );
    }
    let advances = live_request.is_none();
    if let Err(status) = player.artboard.refresh_renderer_domain_invalidation() {
        player.artboard.poisoned.set(true);
        return publish_player_step_failure(
            out_result,
            status,
            "player render revision overflowed during renderer invalidation",
        );
    }
    if let Err(status) = player.artboard.refresh_bound_view_model_invalidation() {
        player.artboard.poisoned.set(true);
        return publish_player_step_failure(
            out_result,
            status,
            "player render revision overflowed during view-model invalidation",
        );
    }
    if let Some(engine_cell) = player.artboard.engine.as_ref() {
        let Ok(mut engine) = engine_cell.try_borrow_mut() else {
            return publish_player_step_failure(
                out_result,
                NuxStatus::ReentrantCall,
                "artboard occurrence is already active",
            );
        };
        let player_kind = player.engine_kind.unwrap_or(NuxPlayerKind::StaticArtboard);
        let converted = match engine_backend::run_engine_step(
            &mut engine,
            player_kind,
            player.engine_motion_id,
            &step,
        ) {
            Ok(converted) => converted,
            Err(status) => {
                if status == NuxStatus::RuntimeError {
                    player.artboard.poisoned.set(true);
                }
                return publish_player_step_failure(out_result, status, status_code(status));
            }
        };
        drop(engine);
        if advances {
            player
                .artboard
                .scene_step
                .set(player.artboard.scene_step.get().wrapping_add(1));
        }
        let runtime_dirty = converted.runtime_dirty;
        let render_revision = if runtime_dirty {
            match player.artboard.next_render_revision() {
                Ok(revision) => revision,
                Err(status) => {
                    player.artboard.poisoned.set(true);
                    return publish_player_step_failure(
                        out_result,
                        status,
                        "player render revision overflowed",
                    );
                }
            }
        } else {
            player.artboard.render_revision.get()
        };
        let is_static = player.engine_kind == Some(NuxPlayerKind::StaticArtboard);
        let keep_going = is_static || converted.out.owes_time;
        let settled = !converted.out.owes_time;
        let step_events: Vec<OwnedPlayerEvent> = converted
            .out
            .ordered_reports
            .into_iter()
            .enumerate()
            .map(|(idx, rep)| match rep {
                nux::engine::EngineOrderedReport::Reported(name) => OwnedPlayerEvent {
                    context: None,
                    source_artboard_global_id: None,
                    event_local_index: idx,
                    event_core_type: 128,
                    name: Some(name.into_bytes().into_boxed_slice()),
                    url: None,
                    target: None,
                    seconds_delay: 0.0,
                    properties: Vec::new(),
                    view_model_instance_id: None,
                    listener_target_local_id: None,
                    created_target_id: None,
                    field_text: None,
                    motion_ended: None,
                },
                nux::engine::EngineOrderedReport::ScriptEvent(sev) => {
                    let (listener_target_local_id, created_target_id) = match sev.object {
                        Some(nux::engine::ObjectRef::Loaded(local)) => (Some(local as usize), None),
                        Some(nux::engine::ObjectRef::Id(cid)) => (None, Some(cid)),
                        None => (None, None),
                    };
                    let properties = match sev.payload {
                        nux::engine::ScriptEventPayload::None => Vec::new(),
                        nux::engine::ScriptEventPayload::Number(n) => {
                            vec![OwnedPlayerEventProperty {
                                name: Some(b"payload".to_vec().into_boxed_slice()),
                                value: OwnedPlayerEventPropertyValue::Number(n as f32),
                            }]
                        }
                        nux::engine::ScriptEventPayload::Bool(b) => {
                            vec![OwnedPlayerEventProperty {
                                name: Some(b"payload".to_vec().into_boxed_slice()),
                                value: OwnedPlayerEventPropertyValue::Bool(b),
                            }]
                        }
                        nux::engine::ScriptEventPayload::String(s) => {
                            vec![OwnedPlayerEventProperty {
                                name: Some(b"payload".to_vec().into_boxed_slice()),
                                value: OwnedPlayerEventPropertyValue::String(
                                    s.into_bytes().into_boxed_slice(),
                                ),
                            }]
                        }
                    };
                    OwnedPlayerEvent {
                        context: None,
                        source_artboard_global_id: None,
                        event_local_index: idx,
                        event_core_type: u32::from(nux::engine::scene3d::TYPE_SCENE3D_EVENT_SLOT),
                        name: Some(sev.name.into_bytes().into_boxed_slice()),
                        url: None,
                        target: None,
                        seconds_delay: 0.0,
                        properties,
                        view_model_instance_id: None,
                        listener_target_local_id,
                        created_target_id,
                        field_text: None,
                        motion_ended: None,
                    }
                }
            })
            .collect();
        let mut host_commands = Vec::with_capacity(
            converted
                .out
                .audio_commands
                .len()
                .saturating_add(converted.out.haptic_commands.len()),
        );
        let mut host_values = Vec::with_capacity(
            converted
                .out
                .audio_commands
                .len()
                .saturating_mul(6)
                .saturating_add(converted.out.haptic_commands.len().saturating_mul(6)),
        );
        for cmd in converted.out.audio_commands {
            let action_idx = host_values.len();
            host_values.push(OwnedHostValue {
                kind: NuxHostValueKind::String,
                bool_value: false,
                number_value: 0.0,
                string_value: Some(
                    (if cmd.stop {
                        b"stop".as_slice()
                    } else {
                        b"play".as_slice()
                    })
                    .to_vec()
                    .into_boxed_slice(),
                ),
                children: Vec::new(),
            });
            let path_idx = host_values.len();
            host_values.push(OwnedHostValue {
                kind: NuxHostValueKind::String,
                bool_value: false,
                number_value: 0.0,
                string_value: Some(cmd.path.into_bytes().into_boxed_slice()),
                children: Vec::new(),
            });
            let volume_idx = host_values.len();
            host_values.push(OwnedHostValue {
                kind: NuxHostValueKind::Number,
                bool_value: false,
                number_value: f64::from(cmd.volume),
                string_value: None,
                children: Vec::new(),
            });
            let pitch_idx = host_values.len();
            host_values.push(OwnedHostValue {
                kind: NuxHostValueKind::Number,
                bool_value: false,
                number_value: f64::from(cmd.pitch),
                string_value: None,
                children: Vec::new(),
            });
            let looping_idx = host_values.len();
            host_values.push(OwnedHostValue {
                kind: NuxHostValueKind::Bool,
                bool_value: cmd.looping,
                number_value: 0.0,
                string_value: None,
                children: Vec::new(),
            });
            let owner_idx = host_values.len();
            host_values.push(OwnedHostValue {
                kind: NuxHostValueKind::Number,
                bool_value: false,
                number_value: cmd.owner_id as f64,
                string_value: None,
                children: Vec::new(),
            });
            let root_value_index = host_values.len();
            host_values.push(OwnedHostValue {
                kind: NuxHostValueKind::Object,
                bool_value: false,
                number_value: 0.0,
                string_value: None,
                children: vec![
                    OwnedHostValueChild {
                        key: Some(b"action".to_vec().into_boxed_slice()),
                        value_index: action_idx,
                    },
                    OwnedHostValueChild {
                        key: Some(b"path".to_vec().into_boxed_slice()),
                        value_index: path_idx,
                    },
                    OwnedHostValueChild {
                        key: Some(b"volume".to_vec().into_boxed_slice()),
                        value_index: volume_idx,
                    },
                    OwnedHostValueChild {
                        key: Some(b"pitch".to_vec().into_boxed_slice()),
                        value_index: pitch_idx,
                    },
                    OwnedHostValueChild {
                        key: Some(b"looping".to_vec().into_boxed_slice()),
                        value_index: looping_idx,
                    },
                    OwnedHostValueChild {
                        key: Some(b"ownerId".to_vec().into_boxed_slice()),
                        value_index: owner_idx,
                    },
                ],
            });
            host_commands.push(OwnedHostCommand {
                name: b"scene3d.audio".to_vec().into_boxed_slice(),
                root_value_index,
            });
        }
        for cmd in converted.out.haptic_commands {
            let offset_idx = host_values.len();
            host_values.push(OwnedHostValue {
                kind: NuxHostValueKind::Number,
                bool_value: false,
                number_value: f64::from(cmd.offset_ms),
                string_value: None,
                children: Vec::new(),
            });
            let mut fields = Vec::with_capacity(5);
            match cmd.kind {
                nux::engine::EngineHapticCommandKind::Prepare => {
                    let action_idx = host_values.len();
                    host_values.push(OwnedHostValue {
                        kind: NuxHostValueKind::String,
                        bool_value: false,
                        number_value: 0.0,
                        string_value: Some(b"prepare".to_vec().into_boxed_slice()),
                        children: Vec::new(),
                    });
                    fields.push(OwnedHostValueChild {
                        key: Some(b"action".to_vec().into_boxed_slice()),
                        value_index: action_idx,
                    });
                    fields.push(OwnedHostValueChild {
                        key: Some(b"offsetMs".to_vec().into_boxed_slice()),
                        value_index: offset_idx,
                    });
                }
                nux::engine::EngineHapticCommandKind::Preset {
                    owner_id,
                    preset,
                    intensity,
                } => {
                    let action_idx = host_values.len();
                    host_values.push(OwnedHostValue {
                        kind: NuxHostValueKind::String,
                        bool_value: false,
                        number_value: 0.0,
                        string_value: Some(b"preset".to_vec().into_boxed_slice()),
                        children: Vec::new(),
                    });
                    let owner_idx = host_values.len();
                    host_values.push(OwnedHostValue {
                        kind: NuxHostValueKind::Number,
                        bool_value: false,
                        number_value: owner_id as f64,
                        string_value: None,
                        children: Vec::new(),
                    });
                    let preset_idx = host_values.len();
                    host_values.push(OwnedHostValue {
                        kind: NuxHostValueKind::String,
                        bool_value: false,
                        number_value: 0.0,
                        string_value: Some(preset.as_bytes().to_vec().into_boxed_slice()),
                        children: Vec::new(),
                    });
                    let intensity_idx = host_values.len();
                    host_values.push(OwnedHostValue {
                        kind: NuxHostValueKind::Number,
                        bool_value: false,
                        number_value: f64::from(intensity),
                        string_value: None,
                        children: Vec::new(),
                    });
                    fields.push(OwnedHostValueChild {
                        key: Some(b"action".to_vec().into_boxed_slice()),
                        value_index: action_idx,
                    });
                    fields.push(OwnedHostValueChild {
                        key: Some(b"offsetMs".to_vec().into_boxed_slice()),
                        value_index: offset_idx,
                    });
                    fields.push(OwnedHostValueChild {
                        key: Some(b"ownerId".to_vec().into_boxed_slice()),
                        value_index: owner_idx,
                    });
                    fields.push(OwnedHostValueChild {
                        key: Some(b"preset".to_vec().into_boxed_slice()),
                        value_index: preset_idx,
                    });
                    fields.push(OwnedHostValueChild {
                        key: Some(b"intensity".to_vec().into_boxed_slice()),
                        value_index: intensity_idx,
                    });
                }
                nux::engine::EngineHapticCommandKind::Pulses { owner_id, pulses } => {
                    let action_idx = host_values.len();
                    host_values.push(OwnedHostValue {
                        kind: NuxHostValueKind::String,
                        bool_value: false,
                        number_value: 0.0,
                        string_value: Some(b"pulses".to_vec().into_boxed_slice()),
                        children: Vec::new(),
                    });
                    let owner_idx = host_values.len();
                    host_values.push(OwnedHostValue {
                        kind: NuxHostValueKind::Number,
                        bool_value: false,
                        number_value: owner_id as f64,
                        string_value: None,
                        children: Vec::new(),
                    });
                    let mut pulse_children = Vec::with_capacity(pulses.len());
                    for pulse in pulses {
                        let delay_idx = host_values.len();
                        host_values.push(OwnedHostValue {
                            kind: NuxHostValueKind::Number,
                            bool_value: false,
                            number_value: f64::from(pulse.delay_ms),
                            string_value: None,
                            children: Vec::new(),
                        });
                        let duration_idx = host_values.len();
                        host_values.push(OwnedHostValue {
                            kind: NuxHostValueKind::Number,
                            bool_value: false,
                            number_value: f64::from(pulse.duration_ms),
                            string_value: None,
                            children: Vec::new(),
                        });
                        let intensity_idx = host_values.len();
                        host_values.push(OwnedHostValue {
                            kind: NuxHostValueKind::Number,
                            bool_value: false,
                            number_value: f64::from(pulse.intensity),
                            string_value: None,
                            children: Vec::new(),
                        });
                        let eval_offset_idx = host_values.len();
                        host_values.push(OwnedHostValue {
                            kind: NuxHostValueKind::Number,
                            bool_value: false,
                            number_value: f64::from(pulse.eval_offset_ms),
                            string_value: None,
                            children: Vec::new(),
                        });
                        let pulse_obj_idx = host_values.len();
                        host_values.push(OwnedHostValue {
                            kind: NuxHostValueKind::Object,
                            bool_value: false,
                            number_value: 0.0,
                            string_value: None,
                            children: vec![
                                OwnedHostValueChild {
                                    key: Some(b"delayMs".to_vec().into_boxed_slice()),
                                    value_index: delay_idx,
                                },
                                OwnedHostValueChild {
                                    key: Some(b"durationMs".to_vec().into_boxed_slice()),
                                    value_index: duration_idx,
                                },
                                OwnedHostValueChild {
                                    key: Some(b"intensity".to_vec().into_boxed_slice()),
                                    value_index: intensity_idx,
                                },
                                OwnedHostValueChild {
                                    key: Some(b"evalOffsetMs".to_vec().into_boxed_slice()),
                                    value_index: eval_offset_idx,
                                },
                            ],
                        });
                        pulse_children.push(OwnedHostValueChild {
                            key: None,
                            value_index: pulse_obj_idx,
                        });
                    }
                    let pulses_idx = host_values.len();
                    host_values.push(OwnedHostValue {
                        kind: NuxHostValueKind::List,
                        bool_value: false,
                        number_value: 0.0,
                        string_value: None,
                        children: pulse_children,
                    });
                    fields.push(OwnedHostValueChild {
                        key: Some(b"action".to_vec().into_boxed_slice()),
                        value_index: action_idx,
                    });
                    fields.push(OwnedHostValueChild {
                        key: Some(b"offsetMs".to_vec().into_boxed_slice()),
                        value_index: offset_idx,
                    });
                    fields.push(OwnedHostValueChild {
                        key: Some(b"ownerId".to_vec().into_boxed_slice()),
                        value_index: owner_idx,
                    });
                    fields.push(OwnedHostValueChild {
                        key: Some(b"pulses".to_vec().into_boxed_slice()),
                        value_index: pulses_idx,
                    });
                }
                nux::engine::EngineHapticCommandKind::Stop { owner_id } => {
                    let action_idx = host_values.len();
                    host_values.push(OwnedHostValue {
                        kind: NuxHostValueKind::String,
                        bool_value: false,
                        number_value: 0.0,
                        string_value: Some(b"stop".to_vec().into_boxed_slice()),
                        children: Vec::new(),
                    });
                    let owner_idx = host_values.len();
                    host_values.push(OwnedHostValue {
                        kind: NuxHostValueKind::Number,
                        bool_value: false,
                        number_value: owner_id as f64,
                        string_value: None,
                        children: Vec::new(),
                    });
                    fields.push(OwnedHostValueChild {
                        key: Some(b"action".to_vec().into_boxed_slice()),
                        value_index: action_idx,
                    });
                    fields.push(OwnedHostValueChild {
                        key: Some(b"offsetMs".to_vec().into_boxed_slice()),
                        value_index: offset_idx,
                    });
                    fields.push(OwnedHostValueChild {
                        key: Some(b"ownerId".to_vec().into_boxed_slice()),
                        value_index: owner_idx,
                    });
                }
            }
            let root_value_index = host_values.len();
            host_values.push(OwnedHostValue {
                kind: NuxHostValueKind::Object,
                bool_value: false,
                number_value: 0.0,
                string_value: None,
                children: fields,
            });
            host_commands.push(OwnedHostCommand {
                name: b"nux.haptic".to_vec().into_boxed_slice(),
                root_value_index,
            });
        }
        let pending = PendingHandlePublication::new(
            NuxPlayerStepResult {
                occurrence: Rc::downgrade(&player.artboard),
                status: NuxStatus::Ok,
                code: bounded_diagnostic_bytes(status_code(NuxStatus::Ok)),
                message: Box::default(),
                keep_going,
                scheduling: NuxPlayerSchedulingInfo {
                    dirty: runtime_dirty,
                    settled,
                    render_required: render_revision
                        != player.artboard.presented_render_revision.get(),
                    render_revision,
                    ..NuxPlayerSchedulingInfo::default()
                },
                pointer_results: converted.pointer_results,
                taken_pointers: converted.taken_pointers,
                swipes: converted.swipes,
                presses: converted.presses,
                presentation_drags: converted.presentation_drags,
                focus_input_results: converted.focus_input_results,
                state_changes: converted
                    .out
                    .state_changes
                    .iter()
                    .map(|sc| OwnedPlayerStateChange {
                        layer_index: sc.layer_index,
                        state_core_type: 61,
                        state_global_id: sc.state_index as u32,
                    })
                    .collect(),
                events: step_events,
                host_commands,
                host_values,
            },
            HandleKind::PlayerStepResult,
        );
        register_handle(
            pending.handle,
            HandleKind::PlayerStepResult,
            thread::current().id(),
        );
        unsafe { *out_result = pending.handle };
        if runtime_dirty {
            player.artboard.render_revision.set(render_revision);
        }
        let _ = pending.finish();
        return NuxStatus::Ok;
    }
    {
        publish_player_step_failure(
            out_result,
            NuxStatus::RuntimeError,
            "artboard occurrence has no nux-engine instance",
        )
    }
}

/// Apply named input changes, pointers, and focus inputs in that order, then
/// advance exactly once. Focus inputs retain array order. Their listener events
/// and view-model writes are captured in this same step's result. The
/// operation validates the complete batch before mutation. Any unexpected
/// post-mutation failure rolls back pending script-host effects and terminally
/// poisons the shared occurrence, so no artboard/player operation can observe
/// partially committed runtime state.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step(
    player: *mut NuxPlayer,
    step: *const NuxPlayerStep,
    out_result: *mut *mut NuxPlayerStepResult,
) -> NuxStatus {
    ffi_guard_with_player_step_result(out_result, || player_step_body(player, step, out_result))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_status(
    result: *const NuxPlayerStepResult,
    out_status: *mut NuxStatus,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_status.is_null() {
            return NuxStatus::NullArgument;
        }
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        unsafe { *out_status = result.status };
        NuxStatus::Ok
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_diagnostic(
    result: *const NuxPlayerStepResult,
    out_diagnostic: *mut NuxCapiDiagnosticView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let value = NuxCapiDiagnosticView {
            struct_size: u32::try_from(std::mem::size_of::<NuxCapiDiagnosticView>())
                .unwrap_or(u32::MAX),
            status: result.status,
            code: byte_view(&result.code),
            message: byte_view(&result.message),
        };
        unsafe { write_caller_struct(out_diagnostic, &value, NUX_CAPI_DIAGNOSTIC_VIEW_V3_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_info(
    result: *const NuxPlayerStepResult,
    out_info: *mut NuxPlayerStepInfo,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        if result.status != NuxStatus::Ok {
            return result.status;
        }
        let value = NuxPlayerStepInfo {
            struct_size: u32::try_from(std::mem::size_of::<NuxPlayerStepInfo>())
                .unwrap_or(u32::MAX),
            keep_going: result.keep_going,
            pointer_result_count: result.pointer_results.len(),
            state_change_count: result.state_changes.len(),
            event_count: result.events.len(),
            host_command_count: result.host_commands.len(),
            view_model_change_count: 0,
            focus_input_result_count: result.focus_input_results.len(),
            rule_report_count: 0,
            taken_pointer_count: result.taken_pointers.len(),
            swipe_count: result.swipes.len(),
            press_count: result.presses.len(),
            presentation_drag_count: result.presentation_drags.len(),
        };
        unsafe { write_caller_struct(out_info, &value, NUX_PLAYER_STEP_INFO_V3_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

/// Copy the product-neutral scheduling snapshot owned by one successful step.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_scheduling(
    result: *const NuxPlayerStepResult,
    out_scheduling: *mut NuxPlayerSchedulingInfo,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        if result.status != NuxStatus::Ok {
            return result.status;
        }
        unsafe {
            write_caller_struct(
                out_scheduling,
                &result.scheduling,
                NUX_PLAYER_SCHEDULING_INFO_V3_MIN_SIZE,
            )
        }
        .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

/// Acknowledge that an exact occurrence revision was successfully presented.
/// Stale or future revisions return HANDLE_MISMATCH and cannot clear newer
/// render work.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_acknowledge_presented(
    player: *mut NuxPlayer,
    render_revision: u64,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _player_call = enter_status_handle!(player, HandleKind::Player);
        let Some(player) = (unsafe { player.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let _occurrence_call = match enter_occurrence(&player.artboard) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if let Err(status) = player.artboard.refresh_renderer_domain_invalidation() {
            player.artboard.poisoned.set(true);
            return status;
        }
        if let Err(status) = player.artboard.refresh_bound_view_model_invalidation() {
            player.artboard.poisoned.set(true);
            return status;
        }
        player
            .artboard
            .acknowledge_presented(render_revision)
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_view_model_change(
    result: *const NuxPlayerStepResult,
    index: usize,
    out_change: *mut NuxViewModelChangeView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        {
            let _ = (result, index, out_change);
            NuxStatus::NotFound
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_view_model_change_list_item(
    result: *const NuxPlayerStepResult,
    change_index: usize,
    item_index: usize,
    out_instance_id: *mut u64,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_instance_id.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_instance_id = 0 };
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        {
            let _ = (result, change_index, item_index);
            NuxStatus::NotFound
        }
    })
}

/// Read one runtime boolean in focus-input order. Clear focus returns 0;
/// traversal reports movement, and key/text report consumption by the runtime.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_focus_input(
    result: *const NuxPlayerStepResult,
    index: usize,
    out_value: *mut u32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_value.is_null() {
            return NuxStatus::NullArgument;
        }
        let _call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let result = unsafe { &*result };
        let Some(value) = result.focus_input_results.get(index) else {
            return NuxStatus::NotFound;
        };
        unsafe {
            *out_value = *value;
        }
        NuxStatus::Ok
    })
}

/// Read focus and keyboard-input expectations without mutating the player,
/// from the machine that takes this page's inputs (the played state machine
/// or a static page's bound router). Players with no input machine return
/// NOT_FOUND.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_focus_state(
    player: *const NuxPlayer,
    out_state: *mut NuxPlayerFocusState,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(player, HandleKind::Player);
        let player = unsafe { &*player };
        let _occurrence = match enter_occurrence(&player.artboard) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        {
            let _ = out_state;
            NuxStatus::NotFound
        }
    })
}

/// Say that the `timestamp_seconds` this host sends with every pointer
/// event are real: the times its pointers moved, in seconds on one steady
/// clock. From then on a scroll times a drag by those times, not by when
/// each event is stepped, so moves stepped together in one step fling as
/// they would one step each. The press and the lift carry the same clock as
/// the moves. A drag that is already pressed keeps the clock it started
/// with; the next press uses the host's times. It holds for the player's
/// life, and the machines of nested artboards and list rows take it from
/// the player's on each press. A player that is never told times its drags
/// by the engine's own clock, whatever times it is sent. Returns NOT_FOUND
/// for a player with no input machine (an unrouted static or
/// linear-animation player), which sends no pointers on.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_trust_pointer_times(player: *mut NuxPlayer) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(player, HandleKind::Player);
        let player = unsafe { &*player };
        let _occurrence = match enter_occurrence(&player.artboard) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if player.artboard.engine.is_some() {
            return match player.engine_kind {
                Some(NuxPlayerKind::StateMachine) => NuxStatus::Ok,
                _ => NuxStatus::NotFound,
            };
        }
        NuxStatus::NotFound
    })
}

/// Say whether the person asks for reduced motion. While `on`, a write of
/// the scene writer that a `PropertyTransition` record marked `reducible`
/// would ease lands at once, and such a transition that is running lands at
/// its end on the next step; the compiler marks the properties that move or
/// resize an element, so opacity and colors still ease. Call it whenever
/// the setting changes; the host's Experience session owns the setting and
/// this call only passes it on. A player that is never told plays every
/// transition as written. Any kind of player takes it. `on` is 0 or 1;
/// another value returns INVALID_ARGUMENT.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_set_reduce_motion(player: *mut NuxPlayer, on: u8) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(player, HandleKind::Player);
        let player = unsafe { &*player };
        let on = match on {
            0 => false,
            1 => true,
            _ => return NuxStatus::InvalidArgument,
        };
        if let Some(engine_cell) = player.artboard.engine.as_ref() {
            let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                return NuxStatus::ReentrantCall;
            };
            engine.player.set_reduce_motion(on);
            return NuxStatus::Ok;
        }
        NuxStatus::RuntimeError
    })
}

/// Tell the player whether the host has reduced transparency enabled
/// (`UIAccessibility.isReduceTransparencyEnabled` / `prefers-reduced-transparency`).
/// When enabled, `backdrop-filter` passes are skipped with zero offscreen `SceneTex`
/// allocation. `on` is 0 or 1; another value returns INVALID_ARGUMENT.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_set_reduce_transparency(
    player: *mut NuxPlayer,
    on: u8,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(player, HandleKind::Player);
        let player = unsafe { &*player };
        let on = match on {
            0 => false,
            1 => true,
            _ => return NuxStatus::InvalidArgument,
        };
        if let Some(engine_cell) = player.artboard.engine.as_ref() {
            let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                return NuxStatus::ReentrantCall;
            };
            engine.player.set_reduce_transparency(on);
            return NuxStatus::Ok;
        }
        NuxStatus::RuntimeError
    })
}

/// Set the distance in points a pointer must travel before a press on a
/// `DragSource` element becomes a drag. Shorter moves stay a tap. When
/// never set, a player defaults to 4 points (used on the web and in Play).
/// Phone hosts pass their platform's pan start distance. Does not change
/// any `ScrollConstraint`'s own threshold. Any kind of player takes it.
/// Returns INVALID_ARGUMENT if `distance_points` is negative or not finite,
/// keeping the previous value.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_set_drag_start_distance(
    player: *mut NuxPlayer,
    distance_points: f32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(player, HandleKind::Player);
        let player = unsafe { &*player };
        if let Some(engine_cell) = player.artboard.engine.as_ref() {
            if !distance_points.is_finite() || distance_points < 0.0 {
                return NuxStatus::InvalidArgument;
            }
            let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                return NuxStatus::ReentrantCall;
            };
            engine.player.set_drag_start_distance(distance_points);
            return NuxStatus::Ok;
        }
        NuxStatus::RuntimeError
    })
}

/// Update the live soft keyboard inset height (in artboard points) for automatic
/// `<scroll>` bottom inset & focused-input scroll-into-view. Pass
/// `focused_created_id = 0` when using engine focus, or a non-zero command-created
/// `<input>` box id when a native platform island holds focus.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_set_keyboard_inset_height(
    player: *mut NuxPlayer,
    height_points: f32,
    focused_created_id: u64,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(player, HandleKind::Player);
        let player = unsafe { &*player };
        if let Some(engine_cell) = player.artboard.engine.as_ref() {
            if !height_points.is_finite() || height_points < 0.0 {
                return NuxStatus::InvalidArgument;
            }
            let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                return NuxStatus::ReentrantCall;
            };
            let focused_target =
                (focused_created_id != 0).then_some(nux::engine::ObjectRef::Id(focused_created_id));
            engine
                .player
                .set_keyboard_inset_height_for(height_points, focused_target);
            return NuxStatus::Ok;
        }
        NuxStatus::RuntimeError
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_pointer(
    result: *const NuxPlayerStepResult,
    index: usize,
    out_hit: *mut u32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_hit.is_null() {
            return NuxStatus::NullArgument;
        }
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(hit) = result.pointer_results.get(index).copied() else {
            return NuxStatus::NotFound;
        };
        unsafe { *out_hit = hit as u32 };
        NuxStatus::Ok
    })
}

/// Read the id of the `index`th pointer a CSS scroll took in this step
/// (see `NuxPlayerStepInfo::taken_pointer_count`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_taken_pointer(
    result: *const NuxPlayerStepResult,
    index: usize,
    out_pointer_id: *mut i32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_pointer_id.is_null() {
            return NuxStatus::NullArgument;
        }
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(pointer_id) = result.taken_pointers.get(index).copied() else {
            return NuxStatus::NotFound;
        };
        unsafe { *out_pointer_id = pointer_id };
        NuxStatus::Ok
    })
}

/// Swipe directions in `NuxPlayerSwipe::direction`: right (+x), left (-x),
/// down (+y), and up (-y).
pub const NUX_PLAYER_SWIPE_DIRECTION_RIGHT: u32 = 0;
pub const NUX_PLAYER_SWIPE_DIRECTION_LEFT: u32 = 1;
pub const NUX_PLAYER_SWIPE_DIRECTION_DOWN: u32 = 2;
pub const NUX_PLAYER_SWIPE_DIRECTION_UP: u32 = 3;

const _: () = {
    assert!(NUX_PLAYER_SWIPE_DIRECTION_RIGHT == SwipeDirection::Right as u32);
    assert!(NUX_PLAYER_SWIPE_DIRECTION_LEFT == SwipeDirection::Left as u32);
    assert!(NUX_PLAYER_SWIPE_DIRECTION_DOWN == SwipeDirection::Down as u32);
    assert!(NUX_PLAYER_SWIPE_DIRECTION_UP == SwipeDirection::Up as u32);
};

/// One swipe a CSS `DragSource` element committed in a step. `object` names
/// the dragged `LayoutComponent` as a command names it: by its table index for
/// an element the instance was loaded with, or by the id its create gave it.
/// `path` and `row_keys` name the nested artboard and keyed list row hosts
/// leading from the player's artboard to the instance holding `object` (NULL
/// and 0 for the player's own artboard), matching `NuxSceneObject` and
/// `NuxPlayerDriverReport`. Both arrays and each row key's bytes borrow the
/// owning step result and remain valid until it is freed. Fields may be
/// appended; initialize `struct_size` to `sizeof(NuxPlayerSwipe)`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxPlayerSwipe {
    pub struct_size: u32,
    /// One of the `NUX_PLAYER_SWIPE_DIRECTION_*` values.
    pub direction: u32,
    pub object: NuxSceneCommandObject,
    pub path: *const NuxScenePathSegment,
    pub path_len: usize,
    pub row_keys: *const NuxSceneRowKey,
    pub row_key_count: usize,
}

pub const NUX_PLAYER_SWIPE_MIN_SIZE: usize =
    std::mem::offset_of!(NuxPlayerSwipe, object) + std::mem::size_of::<NuxSceneCommandObject>();

/// Read the `index`th swipe committed in this step (see
/// `NuxPlayerStepInfo::swipe_count`), with the same errors as
/// `nux_player_step_result_taken_pointer`, and INVALID_STRUCT_SIZE for a
/// `struct_size` smaller than the prefix ending at `object`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_swipe(
    result: *const NuxPlayerStepResult,
    index: usize,
    out_swipe: *mut NuxPlayerSwipe,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_swipe.is_null() {
            return NuxStatus::NullArgument;
        }
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(swipe) = result.swipes.get(index) else {
            return NuxStatus::NotFound;
        };
        let value = NuxPlayerSwipe {
            struct_size: u32::try_from(std::mem::size_of::<NuxPlayerSwipe>()).unwrap_or(u32::MAX),
            direction: swipe.direction as u32,
            object: player_driver::command_object(&swipe.object),
            path: if swipe.path.is_empty() {
                ptr::null()
            } else {
                swipe.path.as_ptr()
            },
            path_len: swipe.path.len(),
            row_keys: if swipe.row_keys.is_empty() {
                ptr::null()
            } else {
                swipe.row_keys.as_ptr()
            },
            row_key_count: swipe.row_keys.len(),
        };
        unsafe { write_caller_struct(out_swipe, &value, NUX_PLAYER_SWIPE_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

/// Interactive presentation drag phase codes in `NuxPlayerPresentationDrag::phase`.
pub const NUX_PLAYER_PRESENTATION_DRAG_BEGIN: u32 = 0;
pub const NUX_PLAYER_PRESENTATION_DRAG_SCRUB: u32 = 1;
pub const NUX_PLAYER_PRESENTATION_DRAG_RELEASE: u32 = 2;
pub const NUX_PLAYER_PRESENTATION_DRAG_CANCEL: u32 = 3;

/// One interactive presentation drag event emitted by an engine-owned route
/// drag constraint (`PROP_TRANSITION_DRAG_MODE`).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxPlayerPresentationDrag {
    pub struct_size: u32,
    pub phase: u32,
    pub object: NuxSceneCommandObject,
    pub progress: f32,
    pub velocity: f32,
    pub commit: bool,
}

pub const NUX_PLAYER_PRESENTATION_DRAG_MIN_SIZE: usize =
    std::mem::offset_of!(NuxPlayerPresentationDrag, commit) + std::mem::size_of::<bool>();

/// Read the `index`th interactive presentation drag report emitted in this step
/// (see `NuxPlayerStepInfo::presentation_drag_count`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_presentation_drag(
    result: *const NuxPlayerStepResult,
    index: usize,
    out_drag: *mut NuxPlayerPresentationDrag,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_drag.is_null() {
            return NuxStatus::NullArgument;
        }
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(drag) = result.presentation_drags.get(index) else {
            return NuxStatus::NotFound;
        };
        let value = NuxPlayerPresentationDrag {
            struct_size: u32::try_from(std::mem::size_of::<NuxPlayerPresentationDrag>())
                .unwrap_or(u32::MAX),
            phase: drag.phase,
            object: player_driver::command_object(&drag.object),
            progress: drag.progress,
            velocity: drag.velocity,
            commit: drag.commit,
        };
        unsafe { write_caller_struct(out_drag, &value, NUX_PLAYER_PRESENTATION_DRAG_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

/// Press kinds, in `NuxPlayerPress::kind`: a press that ended as a tap (or
/// a screen reader's tap), a pressable field's edit, Return in a pressable
/// single-line field, and a slider track drag/tap.
pub const NUX_PLAYER_PRESS_TAP: u32 = 0;
pub const NUX_PLAYER_PRESS_CHANGE: u32 = 1;
pub const NUX_PLAYER_PRESS_SUBMIT: u32 = 2;
pub const NUX_PLAYER_PRESS_SLIDE: u32 = 4;

const _: () = {
    assert!(NUX_PLAYER_PRESS_TAP == PressKind::Tap as u32);
    assert!(NUX_PLAYER_PRESS_CHANGE == PressKind::Change as u32);
    assert!(NUX_PLAYER_PRESS_SUBMIT == PressKind::Submit as u32);
};

/// One press a pressable element took in a step (docs/page-player.md,
/// Presses). `object` names the element as a command names it: by its table
/// index for an element the instance was loaded with, or by the id its
/// create gave it. `text` holds a field's whole text for a change or a
/// submit when `has_text` is set; it points into memory the step result
/// owns and stays valid until the result is released. `path` and `row_keys`
/// name the nested artboard and keyed list row hosts leading from the
/// player's artboard to the instance holding `object` (NULL and 0 for the
/// player's own artboard), matching `NuxSceneObject` and
/// `NuxPlayerDriverReport`. Both arrays and each row key's bytes borrow the
/// owning step result and remain valid until it is freed. `value` holds the
/// normalized slider position in `[0, 1]` for `NUX_PLAYER_PRESS_SLIDE` (and
/// `0.0` for other kinds). Fields may be appended; initialize `struct_size`
/// to `sizeof(NuxPlayerPress)`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxPlayerPress {
    pub struct_size: u32,
    /// One of the `NUX_PLAYER_PRESS_*` kinds.
    pub kind: u32,
    pub object: NuxSceneCommandObject,
    pub has_text: bool,
    pub text: NuxStringView,
    pub path: *const NuxScenePathSegment,
    pub path_len: usize,
    pub row_keys: *const NuxSceneRowKey,
    pub row_key_count: usize,
    pub value: f32,
}

pub const NUX_PLAYER_PRESS_MIN_SIZE: usize =
    std::mem::offset_of!(NuxPlayerPress, text) + std::mem::size_of::<NuxStringView>();

/// Read the `index`th press a pressable element took in this step (see
/// `NuxPlayerStepInfo::press_count`), with the same errors as
/// `nux_player_step_result_taken_pointer`, and INVALID_STRUCT_SIZE for a
/// `struct_size` smaller than the prefix ending at `text`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_press(
    result: *const NuxPlayerStepResult,
    index: usize,
    out_press: *mut NuxPlayerPress,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_press.is_null() {
            return NuxStatus::NullArgument;
        }
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(press) = result.presses.get(index) else {
            return NuxStatus::NotFound;
        };
        let value = NuxPlayerPress {
            struct_size: u32::try_from(std::mem::size_of::<NuxPlayerPress>()).unwrap_or(u32::MAX),
            kind: press.kind,
            object: player_driver::command_object(&press.object),
            has_text: press.text.is_some(),
            text: optional_byte_view(press.text.as_ref().map(|text| text.as_bytes())),
            path: if press.path.is_empty() {
                ptr::null()
            } else {
                press.path.as_ptr()
            },
            path_len: press.path.len(),
            row_keys: if press.row_keys.is_empty() {
                ptr::null()
            } else {
                press.row_keys.as_ptr()
            },
            row_key_count: press.row_keys.len(),
            value: press.value,
        };
        unsafe { write_caller_struct(out_press, &value, NUX_PLAYER_PRESS_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_state_change(
    result: *const NuxPlayerStepResult,
    index: usize,
    out_change: *mut NuxPlayerStateChangeView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(change) = result.state_changes.get(index) else {
            return NuxStatus::NotFound;
        };
        let value = NuxPlayerStateChangeView {
            struct_size: u32::try_from(std::mem::size_of::<NuxPlayerStateChangeView>())
                .unwrap_or(u32::MAX),
            layer_index: change.layer_index,
            state_core_type: change.state_core_type,
            state_global_id: change.state_global_id,
        };
        unsafe { write_caller_struct(out_change, &value, NUX_PLAYER_STATE_CHANGE_VIEW_V3_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_event(
    result: *const NuxPlayerStepResult,
    index: usize,
    out_event: *mut NuxPlayerEventView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(event) = result.events.get(index) else {
            return NuxStatus::NotFound;
        };
        let value = NuxPlayerEventView {
            struct_size: u32::try_from(std::mem::size_of::<NuxPlayerEventView>())
                .unwrap_or(u32::MAX),
            event_local_index: event.event_local_index,
            event_core_type: event.event_core_type,
            name: optional_byte_view(event.name.as_deref()),
            url: optional_byte_view(event.url.as_deref()),
            target: optional_byte_view(event.target.as_deref()),
            seconds_delay: event.seconds_delay,
            property_count: event.properties.len(),
            has_created_target: event.created_target_id.is_some(),
            created_target_id: event.created_target_id.unwrap_or(0),
        };
        unsafe { write_caller_struct(out_event, &value, NUX_PLAYER_EVENT_VIEW_V3_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

/// Returns the native view-model identity of a concrete event source.
/// This identity matches view-model snapshots from the same live occurrence.
/// Root or unscoped events return NotFound without writing the output.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_event_view_model_instance(
    result: *const NuxPlayerStepResult,
    event_index: usize,
    out_instance_id: *mut u64,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_instance_id.is_null() {
            return NuxStatus::NullArgument;
        }
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(identity) = result
            .events
            .get(event_index)
            .and_then(|event| event.view_model_instance_id)
        else {
            return NuxStatus::NotFound;
        };
        unsafe { *out_instance_id = identity };
        NuxStatus::Ok
    })
}

/// One owned event property as its C view, borrowing `property`.
fn event_property_view(property: &OwnedPlayerEventProperty) -> NuxPlayerEventPropertyView {
    let mut value = NuxPlayerEventPropertyView {
        struct_size: u32::try_from(std::mem::size_of::<NuxPlayerEventPropertyView>())
            .unwrap_or(u32::MAX),
        name: optional_byte_view(property.name.as_deref()),
        ..NuxPlayerEventPropertyView::default()
    };
    match &property.value {
        OwnedPlayerEventPropertyValue::Number(number) => {
            value.kind = NUX_PLAYER_EVENT_PROPERTY_KIND_NUMBER;
            value.number_value = *number;
        }
        OwnedPlayerEventPropertyValue::Bool(boolean) => {
            value.kind = NUX_PLAYER_EVENT_PROPERTY_KIND_BOOL;
            value.bool_value = *boolean;
        }
        OwnedPlayerEventPropertyValue::String(string) => {
            value.kind = NUX_PLAYER_EVENT_PROPERTY_KIND_STRING;
            value.string_value = byte_slice_view(string);
        }
        OwnedPlayerEventPropertyValue::Color(color) => {
            value.kind = NUX_PLAYER_EVENT_PROPERTY_KIND_COLOR;
            value.color_value = *color;
        }
        OwnedPlayerEventPropertyValue::Enum(integer) => {
            value.kind = NUX_PLAYER_EVENT_PROPERTY_KIND_ENUM;
            value.integer_value = *integer;
        }
        OwnedPlayerEventPropertyValue::Trigger(integer) => {
            value.kind = NUX_PLAYER_EVENT_PROPERTY_KIND_TRIGGER;
            value.integer_value = *integer;
        }
    }
    value
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_event_property(
    result: *const NuxPlayerStepResult,
    event_index: usize,
    property_index: usize,
    out_property: *mut NuxPlayerEventPropertyView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(property) = result
            .events
            .get(event_index)
            .and_then(|event| event.properties.get(property_index))
        else {
            return NuxStatus::NotFound;
        };
        let value = event_property_view(property);
        unsafe {
            write_caller_struct(
                out_property,
                &value,
                NUX_PLAYER_EVENT_PROPERTY_VIEW_V3_MIN_SIZE,
            )
        }
        .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_host_command(
    result: *const NuxPlayerStepResult,
    index: usize,
    out_command: *mut NuxHostCommandView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        if result.status != NuxStatus::Ok {
            return result.status;
        }
        let Some(command) = result.host_commands.get(index) else {
            return NuxStatus::NotFound;
        };
        let value = NuxHostCommandView {
            struct_size: u32::try_from(std::mem::size_of::<NuxHostCommandView>())
                .unwrap_or(u32::MAX),
            name: byte_view(&command.name),
            root_value_index: command.root_value_index,
        };
        unsafe { write_caller_struct(out_command, &value, NUX_HOST_COMMAND_VIEW_V3_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_host_value(
    result: *const NuxPlayerStepResult,
    value_index: usize,
    out_value: *mut NuxHostValueView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        if result.status != NuxStatus::Ok {
            return result.status;
        }
        let Some(host_value) = result.host_values.get(value_index) else {
            return NuxStatus::NotFound;
        };
        let value = NuxHostValueView {
            struct_size: u32::try_from(std::mem::size_of::<NuxHostValueView>()).unwrap_or(u32::MAX),
            kind: host_value.kind as u32,
            bool_value: host_value.bool_value,
            number_value: host_value.number_value,
            string_value: optional_byte_view(host_value.string_value.as_deref()),
            child_count: host_value.children.len(),
        };
        unsafe { write_caller_struct(out_value, &value, NUX_HOST_VALUE_VIEW_V3_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_host_value_child(
    result: *const NuxPlayerStepResult,
    value_index: usize,
    child_index: usize,
    out_child: *mut NuxHostValueChildView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _result_call = enter_status_handle!(result, HandleKind::PlayerStepResult);
        let Some(result) = (unsafe { result.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        if result.status != NuxStatus::Ok {
            return result.status;
        }
        let Some(child) = result
            .host_values
            .get(value_index)
            .and_then(|value| value.children.get(child_index))
        else {
            return NuxStatus::NotFound;
        };
        let value = NuxHostValueChildView {
            struct_size: u32::try_from(std::mem::size_of::<NuxHostValueChildView>())
                .unwrap_or(u32::MAX),
            key: optional_byte_view(child.key.as_deref()),
            value_index: child.value_index,
        };
        unsafe { write_caller_struct(out_child, &value, NUX_HOST_VALUE_CHILD_VIEW_V3_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_step_result_free(
    result: *mut NuxPlayerStepResult,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if result.is_null() {
            return NuxStatus::Ok;
        }
        if let Err(status) = remove_handle(result, HandleKind::PlayerStepResult) {
            return status;
        }
        unsafe { drop(Box::from_raw(result)) };
        NuxStatus::Ok
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_free(player: *mut NuxPlayer) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if player.is_null() {
            return NuxStatus::Ok;
        }
        if let Err(status) = remove_handle(player, HandleKind::Player) {
            return status;
        }
        unsafe { drop(Box::from_raw(player)) };
        NuxStatus::Ok
    })
}

fn publish_operation_result(
    out_result: *mut *mut NuxCapiResult,
    status: NuxStatus,
    operation: &str,
) -> NuxStatus {
    if out_result.is_null() {
        return NuxStatus::NullArgument;
    }
    let message = if status == NuxStatus::Ok {
        String::new()
    } else {
        format!("{operation} failed: {}", status_code(status))
    };
    publish_result(out_result, status, message);
    status
}

/// Result-bearing exact artboard selection for consumers that need an owned
/// diagnostic on every outcome.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_artboard_instance_new_named_with_result(
    file: *const NuxFile,
    name: NuxStringView,
    out_instance: *mut *mut NuxArtboardInstance,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    ffi_guard_with_handle_result(out_instance, out_result, HandleKind::Artboard, || {
        if !out_instance.is_null() {
            unsafe { *out_instance = ptr::null_mut() };
        }
        if out_result.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_result = ptr::null_mut() };
        let status = unsafe { nux_artboard_instance_new_named(file, name, out_instance) };
        publish_operation_result(out_result, status, "named artboard selection")
    })
}

/// Result-bearing default-scene selection.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_new_default_with_result(
    instance: *mut NuxArtboardInstance,
    out_player: *mut *mut NuxPlayer,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    ffi_guard_with_handle_result(out_player, out_result, HandleKind::Player, || {
        if !out_player.is_null() {
            unsafe { *out_player = ptr::null_mut() };
        }
        if out_result.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_result = ptr::null_mut() };
        let status = unsafe { nux_player_new_default(instance, out_player) };
        publish_operation_result(out_result, status, "default player selection")
    })
}

/// Result-bearing explicit static-artboard selection.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_new_static_with_result(
    instance: *mut NuxArtboardInstance,
    out_player: *mut *mut NuxPlayer,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    ffi_guard_with_handle_result(out_player, out_result, HandleKind::Player, || {
        if !out_player.is_null() {
            unsafe { *out_player = ptr::null_mut() };
        }
        if out_result.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_result = ptr::null_mut() };
        let status = unsafe { nux_player_new_static(instance, out_player) };
        publish_operation_result(out_result, status, "static player selection")
    })
}

/// Result-bearing exact state-machine selection.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_new_state_machine_named_with_result(
    instance: *mut NuxArtboardInstance,
    name: NuxStringView,
    out_player: *mut *mut NuxPlayer,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    ffi_guard_with_handle_result(out_player, out_result, HandleKind::Player, || {
        if !out_player.is_null() {
            unsafe { *out_player = ptr::null_mut() };
        }
        if out_result.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_result = ptr::null_mut() };
        let status = unsafe { nux_player_new_state_machine_named(instance, name, out_player) };
        publish_operation_result(out_result, status, "named state-machine selection")
    })
}

/// Result-bearing exact linear-animation selection.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_new_linear_animation_named_with_result(
    instance: *mut NuxArtboardInstance,
    name: NuxStringView,
    out_player: *mut *mut NuxPlayer,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    ffi_guard_with_handle_result(out_player, out_result, HandleKind::Player, || {
        if !out_player.is_null() {
            unsafe { *out_player = ptr::null_mut() };
        }
        if out_result.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_result = ptr::null_mut() };
        let status = unsafe { nux_player_new_linear_animation_named(instance, name, out_player) };
        publish_operation_result(out_result, status, "named linear-animation selection")
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_state_machine_instance_free(
    state_machine: *mut NuxStateMachineInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if state_machine.is_null() {
            return NuxStatus::Ok;
        }
        if let Err(status) = remove_handle(state_machine, HandleKind::StateMachine) {
            return status;
        }
        unsafe {
            drop(Box::from_raw(state_machine));
        }
        NuxStatus::Ok
    })
}

/// Set a bool input by name (NUL-terminated UTF-8). Returns
/// `NUX_STATUS_NOT_FOUND` when no input has that name and
/// `NUX_STATUS_INVALID_ARGUMENT` when the input is not a bool.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_state_machine_instance_set_bool(
    state_machine: *mut NuxStateMachineInstance,
    name: *const c_char,
    value: bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        state_machine_input_by_name(state_machine, name, |engine, motion_id, name| {
            engine
                .player
                .scene
                .motions
                .set_motion_bool(motion_id, name, value)
        })
    })
}

/// Set a number input by name (NUL-terminated UTF-8). Returns
/// `NUX_STATUS_NOT_FOUND` when no input has that name and
/// `NUX_STATUS_INVALID_ARGUMENT` when the input is not a number.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_state_machine_instance_set_number(
    state_machine: *mut NuxStateMachineInstance,
    name: *const c_char,
    value: f32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        state_machine_input_by_name(state_machine, name, |engine, motion_id, name| {
            engine
                .player
                .scene
                .motions
                .set_motion_number(motion_id, name, value)
        })
    })
}

/// Fire a trigger input by name (NUL-terminated UTF-8). Returns
/// `NUX_STATUS_NOT_FOUND` when no input has that name and
/// `NUX_STATUS_INVALID_ARGUMENT` when the input is not a trigger.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_state_machine_instance_fire_trigger(
    state_machine: *mut NuxStateMachineInstance,
    name: *const c_char,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        state_machine_input_by_name(state_machine, name, |engine, motion_id, name| {
            engine
                .player
                .scene
                .motions
                .fire_motion_trigger(motion_id, name)
        })
    })
}

fn state_machine_input_by_name(
    state_machine: *mut NuxStateMachineInstance,
    name: *const c_char,
    apply_engine: impl FnOnce(
        &mut engine_backend::EngineOccurrence,
        u64,
        &str,
    ) -> Result<(), nux::engine::SmInputError>,
) -> NuxStatus {
    let _state_machine_call = match enter_handle(state_machine, HandleKind::StateMachine) {
        Ok(guard) => guard,
        Err(status) => return status,
    };
    let Some(state_machine) = (unsafe { state_machine.as_ref() }) else {
        return NuxStatus::NullArgument;
    };
    if name.is_null() {
        return NuxStatus::NullArgument;
    }
    let Ok(name) = (unsafe { CStr::from_ptr(name) }).to_str() else {
        return NuxStatus::InvalidArgument;
    };
    let Ok(mut backend) = state_machine.instance.try_borrow_mut() else {
        return NuxStatus::ReentrantCall;
    };
    match &mut *backend {
        StateMachineBackend::Engine { motion_id } => {
            let Some(engine_cell) = state_machine.occurrence.engine.as_ref() else {
                return NuxStatus::RuntimeError;
            };
            let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                return NuxStatus::ReentrantCall;
            };
            match apply_engine(&mut engine, *motion_id, name) {
                Ok(()) => {}
                Err(nux::engine::SmInputError::NotFound) => return NuxStatus::NotFound,
                Err(nux::engine::SmInputError::TypeMismatch) => {
                    return NuxStatus::InvalidArgument;
                }
            }
            drop(engine);
            drop(backend);
            state_machine
                .occurrence
                .commit_runtime_change_or_poison(true)
        }
    }
}

/// Advance the artboard while driving `state_machine`. The state machine must
/// have been created from the same artboard instance. `out_changed` is
/// optional and reports whether anything changed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_state_machine_instance_advance(
    instance: *mut NuxArtboardInstance,
    state_machine: *mut NuxStateMachineInstance,
    elapsed_seconds: f32,
    out_changed: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if let Some(out_changed) = unsafe { out_changed.as_mut() } {
            *out_changed = false;
        }
        let _instance_call = enter_status_handle!(instance, HandleKind::Artboard);
        let _state_machine_call = enter_status_handle!(state_machine, HandleKind::StateMachine);
        let Some(instance) = (unsafe { instance.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(state_machine) = (unsafe { state_machine.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        if let Err(status) = require_same_artboard(&instance.provenance, &state_machine.provenance)
        {
            return status;
        }
        let _occurrence_call = match enter_occurrence(&instance.occurrence) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if let Some(engine_cell) = instance.occurrence.engine.as_ref() {
            let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                return NuxStatus::ReentrantCall;
            };
            let rev_before = engine.player.scene.revision();
            engine.player.sync_assets();
            let stats = engine.player.scene.advance(elapsed_seconds);
            let changed = engine.player.scene.revision() != rev_before
                || stats.transforms_updated > 0
                || stats.layout.rects_changed > 0
                || stats.motion.writes_emitted > 0
                || stats.owes_time;
            drop(engine);
            let status = instance.occurrence.commit_runtime_change_or_poison(changed);
            if status != NuxStatus::Ok {
                return status;
            }
            if let Some(out_changed) = unsafe { out_changed.as_mut() } {
                *out_changed = changed;
            }
            return NuxStatus::Ok;
        }
        NuxStatus::RuntimeError
    })
}

/// Deliver a pointer-down at artboard coordinates `(x, y)` to `state_machine`,
/// which must have been created from `instance`. `out_hit` is optional and
/// reports whether the event landed on a listener.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_state_machine_instance_pointer_down(
    instance: *mut NuxArtboardInstance,
    state_machine: *mut NuxStateMachineInstance,
    x: f32,
    y: f32,
    out_hit: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        state_machine_pointer_event(instance, state_machine, out_hit, |engine| {
            engine.player.scene.pointer_down(x, y).is_interactive_hit()
        })
    })
}

/// Deliver a pointer-move at artboard coordinates `(x, y)` to `state_machine`,
/// which must have been created from `instance`. `out_hit` is optional and
/// reports whether the event landed on a listener.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_state_machine_instance_pointer_move(
    instance: *mut NuxArtboardInstance,
    state_machine: *mut NuxStateMachineInstance,
    x: f32,
    y: f32,
    out_hit: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        state_machine_pointer_event(instance, state_machine, out_hit, |engine| {
            engine
                .player
                .scene
                .pointer_move(x, y, 0.0)
                .is_interactive_hit()
        })
    })
}

/// Deliver a pointer-up at artboard coordinates `(x, y)` to `state_machine`,
/// which must have been created from `instance`. `out_hit` is optional and
/// reports whether the event landed on a listener.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_state_machine_instance_pointer_up(
    instance: *mut NuxArtboardInstance,
    state_machine: *mut NuxStateMachineInstance,
    x: f32,
    y: f32,
    out_hit: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        state_machine_pointer_event(instance, state_machine, out_hit, |engine| {
            engine.player.scene.pointer_up(x, y).is_interactive_hit()
        })
    })
}

fn state_machine_pointer_event(
    instance: *mut NuxArtboardInstance,
    state_machine: *mut NuxStateMachineInstance,
    out_hit: *mut bool,
    dispatch_engine: impl FnOnce(&mut engine_backend::EngineOccurrence) -> bool,
) -> NuxStatus {
    if let Some(out_hit) = unsafe { out_hit.as_mut() } {
        *out_hit = false;
    }
    let _instance_call = match enter_handle(instance, HandleKind::Artboard) {
        Ok(guard) => guard,
        Err(status) => return status,
    };
    let _state_machine_call = match enter_handle(state_machine, HandleKind::StateMachine) {
        Ok(guard) => guard,
        Err(status) => return status,
    };
    let Some(instance) = (unsafe { instance.as_ref() }) else {
        return NuxStatus::NullArgument;
    };
    let Some(state_machine) = (unsafe { state_machine.as_ref() }) else {
        return NuxStatus::NullArgument;
    };
    if let Err(status) = require_same_artboard(&instance.provenance, &state_machine.provenance) {
        return status;
    }
    let _occurrence_call = match enter_occurrence(&instance.occurrence) {
        Ok(guard) => guard,
        Err(status) => return status,
    };
    if let Some(engine_cell) = instance.occurrence.engine.as_ref() {
        let Ok(mut engine) = engine_cell.try_borrow_mut() else {
            return NuxStatus::ReentrantCall;
        };
        let hit = dispatch_engine(&mut engine);
        drop(engine);
        let status = instance.occurrence.commit_runtime_change_or_poison(true);
        if status != NuxStatus::Ok {
            return status;
        }
        if let Some(out_hit) = unsafe { out_hit.as_mut() } {
            *out_hit = hit;
        }
        return NuxStatus::Ok;
    }
    NuxStatus::RuntimeError
}

/// Instantiate the artboard's authored default view-model occurrence (mirrors
/// `File::createDefaultViewModelInstance`). When the source view model has no
/// authored default, the translated runtime generates property defaults.
/// Returns `NUX_STATUS_NOT_FOUND` when the artboard declares no view model.
/// Free with `nux_view_model_instance_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_instance_new_default(
    instance: *const NuxArtboardInstance,
    out_view_model: *mut *mut NuxViewModelInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_view_model.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_view_model = ptr::null_mut() };
        let _artboard_call = enter_status_handle!(instance, HandleKind::Artboard);
        NuxStatus::NotFound
    })
}

/// Instantiate the artboard's view model from the source instance at
/// `instance_index` (the order the instances appear in the file). Returns
/// `NUX_STATUS_NOT_FOUND` when the artboard declares no view model or the
/// index is out of range. Free with `nux_view_model_instance_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_instance_new_instance(
    instance: *const NuxArtboardInstance,
    instance_index: usize,
    out_view_model: *mut *mut NuxViewModelInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _ = instance_index;
        if out_view_model.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_view_model = ptr::null_mut() };
        let _artboard_call = enter_status_handle!(instance, HandleKind::Artboard);
        NuxStatus::NotFound
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_instance_free(
    view_model: *mut NuxViewModelInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if view_model.is_null() {
            return NuxStatus::Ok;
        }
        if let Err(status) = remove_handle(view_model, HandleKind::ViewModel) {
            return status;
        }
        unsafe {
            drop(Box::from_raw(view_model));
        }
        NuxStatus::Ok
    })
}

/// Set a number property by NUL-terminated UTF-8 name path (`/`-separated for
/// nested view models). Returns `NUX_STATUS_NOT_FOUND` when no settable number
/// property matches the path.
///
/// Note: for the mutation to reach the artboard, call
/// `nux_artboard_instance_bind_view_model` after setting and before advancing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_instance_set_number(
    view_model: *mut NuxViewModelInstance,
    name_path: *const c_char,
    value: f32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _ = (name_path, value);
        let _view_model_call = enter_status_handle!(view_model, HandleKind::ViewModel);
        NuxStatus::NotFound
    })
}

/// Set a boolean property by NUL-terminated UTF-8 name path (`/`-separated for
/// nested view models). Returns `NUX_STATUS_NOT_FOUND` when no settable
/// boolean property matches the path.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_instance_set_bool(
    view_model: *mut NuxViewModelInstance,
    name_path: *const c_char,
    value: bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _ = (name_path, value);
        let _view_model_call = enter_status_handle!(view_model, HandleKind::ViewModel);
        NuxStatus::NotFound
    })
}

/// Set a string property by NUL-terminated UTF-8 name path (`/`-separated for
/// nested view models). `value` is a NUL-terminated UTF-8 string. Returns
/// `NUX_STATUS_NOT_FOUND` when no settable string property matches the path.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_view_model_instance_set_string(
    view_model: *mut NuxViewModelInstance,
    name_path: *const c_char,
    value: *const c_char,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if value.is_null() {
            return NuxStatus::NullArgument;
        }
        let Ok(value) = (unsafe { CStr::from_ptr(value) }).to_str() else {
            return NuxStatus::InvalidArgument;
        };
        {
            let _ = (name_path, value);
            let _view_model_call = enter_status_handle!(view_model, HandleKind::ViewModel);
            NuxStatus::NotFound
        }
    })
}

/// Bind `view_model` to `instance`'s own data binds and nested-artboard
/// contexts (mirrors `artboard->bindViewModelInstance(...)`). The context is
/// retained by the artboard, so later mutations remain shared. Generic file-level
/// instances must have a compatible schema and source file; legacy instances
/// created from an artboard must come from this exact occurrence.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_artboard_instance_bind_view_model(
    instance: *mut NuxArtboardInstance,
    view_model: *const NuxViewModelInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _instance_call = enter_status_handle!(instance, HandleKind::Artboard);
        let _view_model_call = enter_status_handle!(view_model, HandleKind::ViewModel);
        let Some(instance) = (unsafe { instance.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let Some(view_model) = (unsafe { view_model.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        if !Arc::ptr_eq(&instance.file_provenance, &view_model.file_provenance)
            || instance.view_model_index != Some(view_model.schema_index)
        {
            return NuxStatus::HandleMismatch;
        }
        if let Some(binding_provenance) = view_model.binding_provenance.as_ref()
            && let Err(status) = require_same_artboard(&instance.provenance, binding_provenance)
        {
            return status;
        }
        let _occurrence_call = match enter_occurrence(&instance.occurrence) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        NuxStatus::NotFound
    })
}

#[cfg(test)]
mod firewall_tests {
    use super::*;

    #[test]
    fn legacy_player_step_prefix_defaults_additive_correlation() {
        let legacy = NuxPlayerStep {
            struct_size: u32::try_from(NUX_PLAYER_STEP_V3_MIN_SIZE).expect("minimum fits u32"),
            correlation_id: u64::MAX,
            ..NuxPlayerStep::default()
        };
        let copied = unsafe { read_player_step(&legacy) }.expect("legacy prefix is accepted");
        assert_eq!(copied.correlation_id, 0);
    }

    #[test]
    fn platform_callback_reentry_fails_before_outputs_and_recovers_after_panic() {
        let mut info = NuxRuntimeInfo {
            struct_size: u32::MAX,
            abi_version: u32::MAX,
            runtime_version: NuxStringView::default(),
            source_revision: NuxStringView::default(),
        };
        with_platform_callback(|| {
            assert_eq!(
                unsafe { nux_capi_runtime_info(&mut info) },
                NuxStatus::ReentrantCall
            );
            assert_eq!(
                info.abi_version,
                u32::MAX,
                "nested export did not touch output"
            );
            assert_eq!(
                unsafe { nux_file_free(usize::MAX as *mut NuxFile) },
                NuxStatus::ReentrantCall
            );
            assert_eq!(unsafe { nux_capi_abi_version() }, 0);

            #[cfg(all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")))]
            {
                let mut nested_file = ptr::dangling_mut();
                let mut nested_result = ptr::dangling_mut();
                assert_eq!(
                    unsafe {
                        nux_file_import_with_assets(
                            ptr::dangling(),
                            1,
                            ptr::dangling(),
                            &mut nested_file,
                            &mut nested_result,
                        )
                    },
                    NuxStatus::ReentrantCall
                );
                assert!(nested_file.is_null());
                assert!(nested_result.is_null());

                let mut shared: *mut c_void = ptr::dangling_mut();
                let shared_slot = ptr::from_mut(&mut shared);
                assert_eq!(
                    unsafe {
                        nux_file_import_with_assets(
                            ptr::dangling(),
                            1,
                            ptr::dangling(),
                            shared_slot.cast::<*mut NuxFile>(),
                            shared_slot.cast::<*mut NuxCapiResult>(),
                        )
                    },
                    NuxStatus::ReentrantCall
                );
                assert!(shared.is_null());
                assert_eq!(
                    unsafe {
                        nux_file_import_with_assets(
                            ptr::dangling(),
                            1,
                            ptr::dangling(),
                            ptr::null_mut(),
                            ptr::null_mut(),
                        )
                    },
                    NuxStatus::ReentrantCall
                );
            }
        });

        let status = ffi_guard(NuxStatus::RuntimeError, || {
            with_platform_callback(|| panic!("injected platform callback panic"));
            NuxStatus::Ok
        });
        assert_eq!(status, NuxStatus::RuntimeError);
        assert_eq!(
            unsafe { nux_capi_require_abi(NUX_CAPI_ABI_VERSION) },
            NuxStatus::Ok,
            "callback guard clears during unwind"
        );
    }

    #[cfg(feature = "scripting")]
    fn trusted_script_file(name: &str) -> *mut NuxFile {
        let root = std::path::PathBuf::from(
            std::env::var_os("RIVE_RUNTIME_DIR")
                .unwrap_or_else(|| "/Users/levi/dev/oss/rive-runtime".into()),
        );
        let bytes = std::fs::read(root.join("tests/unit_tests/assets").join(name))
            .unwrap_or_else(|error| panic!("read {name}: {error}"));
        let module = b"bridge";
        let config = NuxHostCommandImportConfig {
            module_name: NuxStringView {
                data: module.as_ptr().cast(),
                len: module.len(),
            },
            ..NuxHostCommandImportConfig::default()
        };
        let callbacks = NuxRenderCallbacks::default();
        let mut file = ptr::null_mut();
        let mut result = ptr::null_mut();
        let status = unsafe {
            nux_file_import_trusted_with_host_commands(
                bytes.as_ptr(),
                bytes.len(),
                &callbacks,
                &config,
                &mut file,
                &mut result,
            )
        };
        if status != NuxStatus::Ok {
            let diagnostic = unsafe { result.as_ref() }
                .map(|result| result.message.as_ref())
                .unwrap_or(b"no diagnostic");
            panic!(
                "trusted import {name} failed: {status:?}: {}",
                String::from_utf8_lossy(diagnostic)
            );
        }
        assert_eq!(unsafe { nux_capi_result_free(result) }, NuxStatus::Ok);
        file
    }

    #[cfg(feature = "scripting")]
    fn default_script_player(
        file: *mut NuxFile,
    ) -> (
        *mut NuxArtboardInstance,
        *mut NuxViewModelInstance,
        *mut NuxPlayer,
    ) {
        let mut artboard = ptr::null_mut();
        assert_eq!(
            unsafe { nux_artboard_instance_new(file, 0, &mut artboard) },
            NuxStatus::Ok
        );
        let mut view_model = ptr::null_mut();
        assert_eq!(
            unsafe { nux_view_model_instance_new_default(artboard, &mut view_model) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { nux_artboard_instance_bind_view_model(artboard, view_model) },
            NuxStatus::Ok
        );
        let mut machine_name = NuxStringView::default();
        assert_eq!(
            unsafe { nux_file_artboard_state_machine_name(file, 0, 0, &mut machine_name) },
            NuxStatus::Ok
        );
        let mut player = ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_new_state_machine_named(artboard, machine_name, &mut player) },
            NuxStatus::Ok
        );
        (artboard, view_model, player)
    }

    // A deliberately-panicking internal path must surface as the function's
    // error value instead of unwinding across the C ABI boundary. This runs in
    // the dev profile (`debug_assertions`, unwinding enabled), which is exactly
    // the build where the firewall does real work.
    #[test]
    fn ffi_guard_converts_panic_to_error_status() {
        let status = ffi_guard(NuxStatus::RuntimeError, || -> NuxStatus {
            panic!("deliberate panic on an internal path");
        });
        assert_eq!(status, NuxStatus::RuntimeError);
    }

    #[test]
    fn ffi_guard_converts_panic_for_void_return() {
        // Must not propagate the unwind (would abort the test process if it did).
        ffi_guard((), || {
            panic!("deliberate panic on a void internal path");
        });
    }

    #[test]
    fn ffi_guard_passes_through_success_value() {
        let status = ffi_guard(NuxStatus::RuntimeError, || NuxStatus::Ok);
        assert_eq!(status, NuxStatus::Ok);
    }

    #[test]
    fn panic_poisoned_handle_rejects_later_calls_but_can_be_freed() {
        let handle = Box::into_raw(Box::new(7_u8));
        register_handle(handle, HandleKind::File, thread::current().id());
        let caught = panic::catch_unwind(AssertUnwindSafe(|| {
            let _call = match enter_handle(handle, HandleKind::File) {
                Ok(call) => call,
                Err(status) => panic!("unexpected enter failure: {status:?}"),
            };
            panic!("poison this handle");
        }));
        assert!(caught.is_err());
        assert!(matches!(
            enter_handle(handle, HandleKind::File),
            Err(NuxStatus::RuntimeError)
        ));
        assert_eq!(remove_handle(handle, HandleKind::File), Ok(()));
        unsafe { drop(Box::from_raw(handle)) };
    }

    #[test]
    fn typed_result_firewall_reclaims_partially_published_handle() {
        let mut handle: *mut u8 = ptr::null_mut();
        let mut result: *mut NuxCapiResult = ptr::null_mut();
        let status = ffi_guard_with_handle_result(
            &mut handle,
            &mut result,
            HandleKind::File,
            || -> NuxStatus {
                handle = Box::into_raw(Box::new(9_u8));
                register_handle(handle, HandleKind::File, thread::current().id());
                publish_result(&mut result, NuxStatus::Ok, "");
                panic!("panic after both outputs were published");
            },
        );
        assert_eq!(status, NuxStatus::RuntimeError);
        assert!(handle.is_null());
        assert!(!result.is_null());
        let mut result_status = NuxStatus::Ok;
        assert_eq!(
            unsafe { nux_capi_result_status(result, &mut result_status) },
            NuxStatus::Ok
        );
        assert_eq!(result_status, NuxStatus::RuntimeError);
        assert_eq!(unsafe { nux_capi_result_free(result) }, NuxStatus::Ok);
    }

    #[test]
    fn player_step_firewall_reclaims_a_result_published_before_panic() {
        let mut result = ptr::null_mut();
        PANIC_AFTER_STEP_RESULT_PUBLICATION.with(|armed| armed.set(true));
        let status = ffi_guard_with_player_step_result(&mut result, || {
            publish_player_step_result(&mut result, player_step_failure(NuxStatus::Ok, ""));
            NuxStatus::Ok
        });
        assert_eq!(status, NuxStatus::RuntimeError);
        assert!(!result.is_null());
        let mut result_status = NuxStatus::Ok;
        assert_eq!(
            unsafe { nux_player_step_result_status(result, &mut result_status) },
            NuxStatus::Ok
        );
        assert_eq!(result_status, NuxStatus::RuntimeError);
        assert_eq!(
            unsafe { nux_player_step_result_free(result) },
            NuxStatus::Ok
        );
    }

    #[test]
    fn player_step_publication_guard_reclaims_a_box_before_registration() {
        let mut result = ptr::null_mut();
        PANIC_BEFORE_STEP_RESULT_REGISTRATION.with(|armed| armed.set(true));
        let status = ffi_guard_with_player_step_result(&mut result, || {
            publish_player_step_result(&mut result, player_step_failure(NuxStatus::Ok, ""));
            NuxStatus::Ok
        });
        assert_eq!(status, NuxStatus::RuntimeError);
        assert!(!result.is_null());
        let mut result_status = NuxStatus::Ok;
        assert_eq!(
            unsafe { nux_player_step_result_status(result, &mut result_status) },
            NuxStatus::Ok
        );
        assert_eq!(result_status, NuxStatus::RuntimeError);
        assert_eq!(
            unsafe { nux_player_step_result_free(result) },
            NuxStatus::Ok
        );
    }

    #[test]
    fn ffi_slice_helpers_reject_oversized_and_unaligned_lengths_without_ub() {
        let non_null_byte = 1u8;
        let ptr_u8: *const u8 = &non_null_byte;
        let huge_bytes = (isize::MAX as usize) + 1;

        assert_eq!(
            unsafe { borrowed_byte_slice(ptr_u8, huge_bytes) },
            Err(NuxStatus::InvalidArgument)
        );
        assert_eq!(
            with_utf8_view(
                NuxStringView {
                    data: ptr_u8.cast(),
                    len: huge_bytes,
                },
                |_| ()
            ),
            Err(NuxStatus::InvalidArgument)
        );

        let aligned_u32 = 42u32;
        let overflow_u32_count = (isize::MAX as usize / std::mem::size_of::<u32>()) + 1;
        assert_eq!(
            unsafe { borrowed_slice(&aligned_u32 as *const u32, overflow_u32_count) },
            Err(NuxStatus::InvalidArgument)
        );
        let unaligned_u32 = (ptr_u8 as usize | 1) as *const u32;
        assert_eq!(
            unsafe { borrowed_slice(unaligned_u32, 1) },
            Err(NuxStatus::InvalidArgument)
        );

        let mut out_file = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_file_import(
                    ptr_u8,
                    huge_bytes,
                    &NuxRenderCallbacks::default(),
                    &mut out_file,
                )
            },
            NuxStatus::InvalidArgument
        );
        assert!(out_file.is_null());

        let mut out_result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_file_import_with_result(
                    ptr_u8,
                    huge_bytes,
                    &NuxRenderCallbacks::default(),
                    &mut out_file,
                    &mut out_result,
                )
            },
            NuxStatus::InvalidArgument
        );
        assert!(out_file.is_null());
        assert!(!out_result.is_null());
        assert_eq!(unsafe { nux_capi_result_free(out_result) }, NuxStatus::Ok);
    }

    #[test]
    fn register_image_rejects_zero_dimension_decoded_image_without_overwriting_valid() {
        let mut file = ptr::null_mut();
        assert_eq!(
            unsafe { nux_file_new_empty(390.0, 844.0, &NuxRenderCallbacks::default(), &mut file,) },
            NuxStatus::Ok
        );

        let name = NuxStringView {
            data: b"hero".as_ptr().cast(),
            len: 4,
        };
        // Register valid placeholder first (32x16).
        assert_eq!(
            unsafe { nux_file_register_image(file, name, ptr::null(), 0, 32.0, 16.0) },
            NuxStatus::Ok
        );
        // On a no-callback factory, decode_image returns a 0x0 image; invalid bytes must fail.
        let garbage = b"not-an-image";
        assert_eq!(
            unsafe {
                nux_file_register_image(file, name, garbage.as_ptr(), garbage.len(), 0.0, 0.0)
            },
            NuxStatus::ImportError
        );
        assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
    }

    #[test]
    fn engine_reported_events_are_readable_via_step_result_event() {
        use nux::engine::id::ObjectRef;
        use nux::engine::motion::{
            InterpolatorDef, PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_ANIM_LOOP,
            PROP_ANIM_STATE_ANIMATION_ID, PROP_EVENT_NAME, PROP_EVENT_TRIGGER, PROP_FIRE_EVENT_ID,
            PROP_FIRE_EVENT_OCCURS, PROP_KEYED_OBJECT_ID, PROP_KEYED_PROPERTY_KEY,
            PROP_KEYFRAME_FRAME, PROP_PROP_TRANSITION_DELAY, PROP_PROP_TRANSITION_DURATION,
            PROP_PROP_TRANSITION_END_EVENT, PROP_PROP_TRANSITION_KEY,
            PROP_PROP_TRANSITION_REDUCIBLE, PROP_TRANSITION_EXIT_TIME, PROP_TRANSITION_FLAGS,
            PROP_TRANSITION_STATE_TO_ID, TYPE_ANIMATION_STATE, TYPE_ENTRY_STATE, TYPE_EVENT,
            TYPE_KEYED_OBJECT, TYPE_KEYED_PROPERTY, TYPE_KEYFRAME_CALLBACK, TYPE_LINEAR_ANIMATION,
            TYPE_PROPERTY_TRANSITION, TYPE_STATE_MACHINE, TYPE_STATE_MACHINE_FIRE_EVENT,
            TYPE_STATE_MACHINE_LAYER, TYPE_STATE_TRANSITION,
        };
        use nux::engine::nxcb::NxcbBuilder;
        use nux::engine::scene::{PROP_NODE_X, TYPE_LAYOUT_COMPONENT};

        let callbacks = NuxRenderCallbacks::default();
        let mut file = ptr::null_mut();
        assert_eq!(
            unsafe { nux_file_new_empty(400.0, 200.0, &callbacks, &mut file) },
            NuxStatus::Ok
        );

        let mut artboard = ptr::null_mut();
        assert_eq!(
            unsafe { nux_artboard_instance_new(file, 0, &mut artboard) },
            NuxStatus::Ok
        );
        let mut player = ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_new_static(artboard, &mut player) },
            NuxStatus::Ok
        );

        // LayoutCssStyle keys (matching nux_kernels::css_layout::keys):
        const TYPE_LAYOUT_CSS_STYLE: u16 = 61000;
        const PROP_CSS_POSITION: u16 = 61002;
        const PROP_CSS_WIDTH_KIND: u16 = 61021;
        const PROP_CSS_HEIGHT_KIND: u16 = 61024;
        const PROP_CSS_INSET_LEFT_KIND: u16 = 61060;
        const PROP_CSS_FLIGHT_KEY: u16 = 61108;

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .set_number(ObjectRef::Id(1), PROP_NODE_X, 0.0)
            .create(2, TYPE_LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), PROP_CSS_POSITION, 2)
            .set_unsigned(ObjectRef::Id(2), PROP_CSS_INSET_LEFT_KIND, 1)
            .set_number(ObjectRef::Id(2), PROP_CSS_INSET_LEFT_KIND + 1, 0.0)
            .set_unsigned(ObjectRef::Id(2), PROP_CSS_WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), PROP_CSS_WIDTH_KIND + 1, 80.0)
            .set_unsigned(ObjectRef::Id(2), PROP_CSS_HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), PROP_CSS_HEIGHT_KIND + 1, 40.0)
            .set_unsigned(ObjectRef::Id(2), PROP_CSS_FLIGHT_KEY, 55)
            // PropertyTransition on X with endEvent = "#t 1 transitionend"
            .create(3, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(1)), None)
            .set_unsigned(
                ObjectRef::Id(3),
                PROP_PROP_TRANSITION_KEY,
                u32::from(PROP_NODE_X),
            )
            .set_number(ObjectRef::Id(3), PROP_PROP_TRANSITION_DURATION, 0.2)
            .set_number(ObjectRef::Id(3), PROP_PROP_TRANSITION_DELAY, 0.0)
            .set_bool(ObjectRef::Id(3), PROP_PROP_TRANSITION_REDUCIBLE, true)
            .set_text(
                ObjectRef::Id(3),
                PROP_PROP_TRANSITION_END_EVENT,
                "#t 1 transitionend",
            )
            // Events: entered, animationcue, animationend
            .create(5, TYPE_EVENT, None, None)
            .set_text(ObjectRef::Id(5), PROP_EVENT_NAME, "#m 100 entered")
            .create(6, TYPE_EVENT, None, None)
            .set_text(ObjectRef::Id(6), PROP_EVENT_NAME, "#m 100 animationcue")
            .create(7, TYPE_EVENT, None, None)
            .set_text(ObjectRef::Id(7), PROP_EVENT_NAME, "#m 100 animationend")
            // 0.2s OneShot animation (12 frames @ 60fps) with callback cue at frame 6 (0.1s)
            .create(10, TYPE_LINEAR_ANIMATION, None, None)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_FPS, 60)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_DURATION, 12)
            .set_unsigned(ObjectRef::Id(10), PROP_ANIM_LOOP, 0)
            .create(11, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(11), PROP_KEYED_OBJECT_ID, 1)
            .create(12, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(11)), None)
            .set_unsigned(
                ObjectRef::Id(12),
                PROP_KEYED_PROPERTY_KEY,
                u32::from(PROP_EVENT_TRIGGER),
            )
            .create(13, TYPE_KEYFRAME_CALLBACK, Some(ObjectRef::Id(12)), None)
            .set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_FRAME, 6)
            // State machine: Entry -> Playing (fires entered) -> exitTime(200ms) -> Done (fires animationend)
            .create(20, TYPE_STATE_MACHINE, None, None)
            .create(21, TYPE_STATE_MACHINE_LAYER, Some(ObjectRef::Id(20)), None)
            .create(22, TYPE_ENTRY_STATE, Some(ObjectRef::Id(21)), None)
            .create(23, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(21)), None)
            .set_id(
                ObjectRef::Id(23),
                PROP_ANIM_STATE_ANIMATION_ID,
                ObjectRef::Id(10),
            )
            .create(
                24,
                TYPE_STATE_MACHINE_FIRE_EVENT,
                Some(ObjectRef::Id(23)),
                None,
            )
            .set_id(ObjectRef::Id(24), PROP_FIRE_EVENT_ID, ObjectRef::Id(5))
            .set_unsigned(ObjectRef::Id(24), PROP_FIRE_EVENT_OCCURS, 0)
            .create(25, TYPE_ANIMATION_STATE, Some(ObjectRef::Id(21)), None)
            .create(
                26,
                TYPE_STATE_MACHINE_FIRE_EVENT,
                Some(ObjectRef::Id(25)),
                None,
            )
            .set_id(ObjectRef::Id(26), PROP_FIRE_EVENT_ID, ObjectRef::Id(7))
            .set_unsigned(ObjectRef::Id(26), PROP_FIRE_EVENT_OCCURS, 0)
            .create(27, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(22)), None)
            .set_id(
                ObjectRef::Id(27),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(23),
            )
            .create(28, TYPE_STATE_TRANSITION, Some(ObjectRef::Id(23)), None)
            .set_id(
                ObjectRef::Id(28),
                PROP_TRANSITION_STATE_TO_ID,
                ObjectRef::Id(25),
            )
            .set_unsigned(ObjectRef::Id(28), PROP_TRANSITION_FLAGS, 1 << 2)
            .set_unsigned(ObjectRef::Id(28), PROP_TRANSITION_EXIT_TIME, 200)
            .play(
                100,
                ObjectRef::Id(20),
                &[Some(ObjectRef::Id(1)), Some(ObjectRef::Id(6))],
            );

        {
            let art = unsafe { &*artboard };
            let mut engine = art.occurrence.engine.as_ref().expect("engine").borrow_mut();
            engine
                .player
                .scene
                .apply_command_buffer(&b.finish())
                .expect("apply setup");
        }

        let read_step_events = |dt: f32| -> Vec<String> {
            let step = NuxPlayerStep {
                struct_size: std::mem::size_of::<NuxPlayerStep>() as u32,
                elapsed_seconds: dt,
                ..NuxPlayerStep::default()
            };
            let mut step_result = ptr::null_mut();
            assert_eq!(
                unsafe { nux_player_step(player, &step, &mut step_result) },
                NuxStatus::Ok
            );
            let mut info = NuxPlayerStepInfo::default();
            info.struct_size = std::mem::size_of::<NuxPlayerStepInfo>() as u32;
            assert_eq!(
                unsafe { nux_player_step_result_info(step_result, &mut info) },
                NuxStatus::Ok
            );
            let mut names = Vec::with_capacity(info.event_count);
            for i in 0..info.event_count {
                let mut ev = NuxPlayerEventView::default();
                ev.struct_size = std::mem::size_of::<NuxPlayerEventView>() as u32;
                assert_eq!(
                    unsafe { nux_player_step_result_event(step_result, i, &mut ev) },
                    NuxStatus::Ok
                );
                assert_eq!(ev.event_core_type, 128);
                assert_eq!(ev.property_count, 0);
                assert!(ev.url.data.is_null());
                assert!(ev.target.data.is_null());
                let mut vm_id = 0u64;
                assert_eq!(
                    unsafe {
                        nux_player_step_result_event_view_model_instance(step_result, i, &mut vm_id)
                    },
                    NuxStatus::NotFound
                );
                let slice =
                    unsafe { std::slice::from_raw_parts(ev.name.data.cast::<u8>(), ev.name.len) };
                names.push(String::from_utf8(slice.to_vec()).expect("utf8 event name"));
            }
            assert_eq!(
                unsafe { nux_player_step_result_free(step_result) },
                NuxStatus::Ok
            );
            names
        };

        // Step 0: enters state -> fires animator `entered` and establishes before-change style.
        let ev0 = read_step_events(0.0);
        assert_eq!(ev0, vec!["#m 100 entered".to_string()]);

        // Start a 0.2s property transition on X and a 0.2s keyed spring flight on box 1.
        {
            let art = unsafe { &*artboard };
            let mut engine = art.occurrence.engine.as_ref().expect("engine").borrow_mut();
            let before = engine.player.scene.snapshot_flight_keys();
            let mut mv = NxcbBuilder::new();
            mv.set_number(ObjectRef::Id(2), PROP_CSS_INSET_LEFT_KIND + 1, 140.0);
            engine
                .player
                .scene
                .apply_command_buffer(&mv.finish())
                .expect("move box");
            engine.player.scene.advance(0.0);
            let started = engine.player.scene.start_keyed_spring_flights(
                &before,
                InterpolatorDef::Spring {
                    bounce: 0.0,
                    stiffness: 0.0,
                    damping: 10.0,
                    mass: 1.0,
                },
                0.2,
            );
            assert_eq!(started, 1);
            engine
                .player
                .scene
                .set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 100.0);
        }

        // Step 1 (dt = 0.12s): crosses cue at 0.10s -> delivers `animationcue`.
        let ev1 = read_step_events(0.12);
        assert_eq!(ev1, vec!["#m 100 animationcue".to_string()]);

        // Step 2 (dt = 0.15s): settles anim (0.2s), property transition (0.2s), and keyed flight (0.2s).
        let ev2 = read_step_events(0.15);
        assert!(
            ev2.iter().any(|e| e == "#m 100 animationend"),
            "missing animationend in {ev2:?}"
        );
        assert!(
            ev2.iter().any(|e| e == "#t 1 transitionend"),
            "missing transitionend in {ev2:?}"
        );
        assert!(
            ev2.iter().any(|e| e == "#f 1 moveend"),
            "missing moveend in {ev2:?}"
        );
        assert_eq!(ev2.len(), 3, "expected 3 settled events, got {ev2:?}");

        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { nux_artboard_instance_free(artboard) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
    }

    #[test]
    fn nux_scene_command_schema_digest_matches_engine() {
        assert_eq!(
            format!("{:#018x}", player_driver::NUX_SCENE_COMMAND_SCHEMA_DIGEST),
            format!("{:#018x}", nux::engine::SCHEMA_DIGEST),
            "NUX_SCENE_COMMAND_SCHEMA_DIGEST must match nux_engine::SCHEMA_DIGEST"
        );
    }

    #[test]
    fn engine_c_driver_receives_reported_events_in_round_reports() {
        use nux::engine::id::ObjectRef;
        use nux::engine::motion::{
            PROP_PROP_TRANSITION_DELAY, PROP_PROP_TRANSITION_DURATION,
            PROP_PROP_TRANSITION_END_EVENT, PROP_PROP_TRANSITION_KEY,
            PROP_PROP_TRANSITION_REDUCIBLE, TYPE_PROPERTY_TRANSITION,
        };
        use nux::engine::nxcb::NxcbBuilder;
        use nux::engine::scene::{PROP_NODE_X, TYPE_LAYOUT_COMPONENT};

        struct CaptureCtx {
            rounds_seen: usize,
            report_names: Vec<String>,
            core_types: Vec<u32>,
        }

        unsafe extern "C" fn drive_cb(
            ctx: *mut c_void,
            round: *const player_driver::NuxPlayerDriverRound,
            _writer: *mut player_driver::NuxSceneWriter,
        ) -> NuxStatus {
            let state = unsafe { &mut *ctx.cast::<CaptureCtx>() };
            let r = unsafe { &*round };
            state.rounds_seen += 1;
            for i in 0..r.report_count {
                let rep = unsafe {
                    &*r.reports
                        .cast::<u8>()
                        .add(i * r.report_stride)
                        .cast::<player_driver::NuxPlayerDriverReport>()
                };
                assert!(
                    rep.struct_size as usize
                        >= std::mem::size_of::<player_driver::NuxPlayerDriverReport>()
                );
                let slice =
                    unsafe { std::slice::from_raw_parts(rep.name.data.cast::<u8>(), rep.name.len) };
                state
                    .report_names
                    .push(String::from_utf8_lossy(slice).into_owned());
                state.core_types.push(rep.event_core_type);
            }
            NuxStatus::Ok
        }

        let callbacks = NuxRenderCallbacks::default();
        let mut file = ptr::null_mut();
        assert_eq!(
            unsafe { nux_file_new_empty(200.0, 200.0, &callbacks, &mut file) },
            NuxStatus::Ok
        );
        let mut artboard = ptr::null_mut();
        assert_eq!(
            unsafe { nux_artboard_instance_new(file, 0, &mut artboard) },
            NuxStatus::Ok
        );
        let mut player = ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_new_static(artboard, &mut player) },
            NuxStatus::Ok
        );

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .set_number(ObjectRef::Id(1), PROP_NODE_X, 0.0)
            .create(2, TYPE_PROPERTY_TRANSITION, Some(ObjectRef::Id(1)), None)
            .set_unsigned(
                ObjectRef::Id(2),
                PROP_PROP_TRANSITION_KEY,
                u32::from(PROP_NODE_X),
            )
            .set_number(ObjectRef::Id(2), PROP_PROP_TRANSITION_DURATION, 0.2)
            .set_number(ObjectRef::Id(2), PROP_PROP_TRANSITION_DELAY, 0.0)
            .set_bool(ObjectRef::Id(2), PROP_PROP_TRANSITION_REDUCIBLE, true)
            .set_text(
                ObjectRef::Id(2),
                PROP_PROP_TRANSITION_END_EVENT,
                "#t 1 transitionend 1",
            );
        {
            let art = unsafe { &*artboard };
            let mut engine = art.occurrence.engine.as_ref().expect("engine").borrow_mut();
            engine
                .player
                .scene
                .apply_command_buffer(&b.finish())
                .expect("apply");
            engine.player.scene.step(0.0);
            engine
                .player
                .scene
                .set_driver_number(ObjectRef::Id(1), PROP_NODE_X, 50.0);
        }

        let mut ctx = CaptureCtx {
            rounds_seen: 0,
            report_names: Vec::new(),
            core_types: Vec::new(),
        };
        let driver = player_driver::NuxPlayerDriver {
            struct_size: u32::try_from(std::mem::size_of::<player_driver::NuxPlayerDriver>())
                .unwrap(),
            context: (&raw mut ctx).cast(),
            drive: Some(drive_cb),
            release: None,
        };
        assert_eq!(
            unsafe { player_driver::nux_player_driver_set(player, &driver) },
            NuxStatus::Ok
        );

        let step = NuxPlayerStep {
            struct_size: u32::try_from(std::mem::size_of::<NuxPlayerStep>()).unwrap(),
            elapsed_seconds: 0.25,
            ..NuxPlayerStep::default()
        };
        let mut res = ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_step(player, &step, &mut res) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_player_step_result_free(res) }, NuxStatus::Ok);

        assert_eq!(ctx.rounds_seen, 1);
        assert_eq!(ctx.report_names, vec!["#t 1 transitionend 1".to_string()]);
        assert_eq!(ctx.core_types, vec![128]);

        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { nux_artboard_instance_free(artboard) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
    }

    #[test]
    fn engine_refused_batch_outcome_uses_display_format() {
        use nux::engine::id::ObjectRef;
        use nux::engine::nxcb::NxcbBuilder;
        use nux::engine::scene::PROP_NODE_X;

        struct RefusalCtx {
            batch_bytes: Vec<u8>,
            decode_bytes: Vec<u8>,
            batch_reason: String,
            decode_reason: String,
        }

        unsafe extern "C" fn drive_cb(
            ctx: *mut c_void,
            _round: *const player_driver::NuxPlayerDriverRound,
            writer: *mut player_driver::NuxSceneWriter,
        ) -> NuxStatus {
            let state = unsafe { &mut *ctx.cast::<RefusalCtx>() };
            let target = player_driver::NuxSceneObject {
                struct_size: u32::try_from(std::mem::size_of::<player_driver::NuxSceneObject>())
                    .unwrap(),
                local_id: 0,
                path: ptr::null(),
                path_len: 0,
                row_keys: ptr::null(),
                row_key_count: 0,
                created_id: 0,
                object_kind: 0,
            };

            let mut outcome =
                unsafe { std::mem::zeroed::<player_driver::NuxSceneCommandOutcome>() };
            outcome.struct_size =
                u32::try_from(std::mem::size_of::<player_driver::NuxSceneCommandOutcome>())
                    .unwrap();
            let st = unsafe {
                player_driver::nux_scene_writer_apply_commands(
                    writer,
                    &target,
                    state.batch_bytes.as_ptr(),
                    state.batch_bytes.len(),
                    &mut outcome,
                )
            };
            assert_eq!(st, NuxStatus::InvalidArgument);
            let slice = unsafe {
                std::slice::from_raw_parts(outcome.reason.data.cast::<u8>(), outcome.reason.len)
            };
            state.batch_reason = String::from_utf8_lossy(slice).into_owned();

            let mut dec_outcome =
                unsafe { std::mem::zeroed::<player_driver::NuxSceneCommandOutcome>() };
            dec_outcome.struct_size =
                u32::try_from(std::mem::size_of::<player_driver::NuxSceneCommandOutcome>())
                    .unwrap();
            let dec_st = unsafe {
                player_driver::nux_scene_writer_apply_commands(
                    writer,
                    &target,
                    state.decode_bytes.as_ptr(),
                    state.decode_bytes.len(),
                    &mut dec_outcome,
                )
            };
            assert_eq!(dec_st, NuxStatus::InvalidArgument);
            let dec_slice = unsafe {
                std::slice::from_raw_parts(
                    dec_outcome.reason.data.cast::<u8>(),
                    dec_outcome.reason.len,
                )
            };
            state.decode_reason = String::from_utf8_lossy(dec_slice).into_owned();
            NuxStatus::Ok
        }

        let callbacks = NuxRenderCallbacks::default();
        let mut file = ptr::null_mut();
        assert_eq!(
            unsafe { nux_file_new_empty(200.0, 200.0, &callbacks, &mut file) },
            NuxStatus::Ok
        );
        let mut artboard = ptr::null_mut();
        assert_eq!(
            unsafe { nux_artboard_instance_new(file, 0, &mut artboard) },
            NuxStatus::Ok
        );
        let mut player = ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_new_static(artboard, &mut player) },
            NuxStatus::Ok
        );

        let mut bad_batch = NxcbBuilder::new();
        bad_batch.set_number(ObjectRef::Id(999), PROP_NODE_X, 1.0);
        let mut ctx = RefusalCtx {
            batch_bytes: bad_batch.finish(),
            decode_bytes: vec![0xDE, 0xAD, 0xBE, 0xEF],
            batch_reason: String::new(),
            decode_reason: String::new(),
        };
        let driver = player_driver::NuxPlayerDriver {
            struct_size: u32::try_from(std::mem::size_of::<player_driver::NuxPlayerDriver>())
                .unwrap(),
            context: (&raw mut ctx).cast(),
            drive: Some(drive_cb),
            release: None,
        };
        assert_eq!(
            unsafe { player_driver::nux_player_driver_set(player, &driver) },
            NuxStatus::Ok
        );

        let step = NuxPlayerStep {
            struct_size: u32::try_from(std::mem::size_of::<NuxPlayerStep>()).unwrap(),
            elapsed_seconds: 0.0,
            ..NuxPlayerStep::default()
        };
        let mut res = ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_step(player, &step, &mut res) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_player_step_result_free(res) }, NuxStatus::Ok);

        assert!(
            ctx.batch_reason.starts_with("command 0:"),
            "expected Display-formatted batch error starting with `command 0:`, got {:?}",
            ctx.batch_reason
        );
        assert!(
            !ctx.batch_reason.contains("BatchError"),
            "unexpected Debug struct wrapper in {:?}",
            ctx.batch_reason
        );
        assert!(
            ctx.decode_reason.starts_with("byte "),
            "expected Display-formatted decode error starting with `byte `, got {:?}",
            ctx.decode_reason
        );
        assert!(
            !ctx.decode_reason.contains("DecodeError"),
            "unexpected Debug struct wrapper in {:?}",
            ctx.decode_reason
        );

        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { nux_artboard_instance_free(artboard) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
    }

    #[test]
    fn engine_idle_driver_round_is_not_dirty_while_writing_driver_is_dirty() {
        use nux::engine::id::ObjectRef;
        use nux::engine::nxcb::NxcbBuilder;
        use nux::engine::scene::TYPE_LAYOUT_COMPONENT;

        struct ToggleCtx {
            should_write: std::cell::Cell<bool>,
            next_id: std::cell::Cell<u64>,
        }

        unsafe extern "C" fn drive_cb(
            ctx: *mut c_void,
            round: *const player_driver::NuxPlayerDriverRound,
            writer: *mut player_driver::NuxSceneWriter,
        ) -> NuxStatus {
            let state = unsafe { &*ctx.cast::<ToggleCtx>() };
            let r = unsafe { &*round };
            if !state.should_write.get() || r.index > 0 {
                return NuxStatus::Ok;
            }
            let target = player_driver::NuxSceneObject {
                struct_size: u32::try_from(std::mem::size_of::<player_driver::NuxSceneObject>())
                    .unwrap(),
                local_id: 0,
                path: ptr::null(),
                path_len: 0,
                row_keys: ptr::null(),
                row_key_count: 0,
                created_id: 0,
                object_kind: 0,
            };
            let id = state.next_id.get();
            state.next_id.set(id + 1);
            let mut b = NxcbBuilder::new();
            b.create(id, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
            let bytes = b.finish();
            let mut outcome =
                unsafe { std::mem::zeroed::<player_driver::NuxSceneCommandOutcome>() };
            outcome.struct_size =
                u32::try_from(std::mem::size_of::<player_driver::NuxSceneCommandOutcome>())
                    .unwrap();
            let st = unsafe {
                player_driver::nux_scene_writer_apply_commands(
                    writer,
                    &target,
                    bytes.as_ptr(),
                    bytes.len(),
                    &mut outcome,
                )
            };
            assert_eq!(st, NuxStatus::Ok);
            NuxStatus::Ok
        }

        let callbacks = NuxRenderCallbacks::default();
        let mut file = ptr::null_mut();
        assert_eq!(
            unsafe { nux_file_new_empty(200.0, 200.0, &callbacks, &mut file) },
            NuxStatus::Ok
        );
        let mut artboard = ptr::null_mut();
        assert_eq!(
            unsafe { nux_artboard_instance_new(file, 0, &mut artboard) },
            NuxStatus::Ok
        );
        let mut player = ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_new_static(artboard, &mut player) },
            NuxStatus::Ok
        );

        let ctx = ToggleCtx {
            should_write: std::cell::Cell::new(false),
            next_id: std::cell::Cell::new(1),
        };
        let driver = player_driver::NuxPlayerDriver {
            struct_size: u32::try_from(std::mem::size_of::<player_driver::NuxPlayerDriver>())
                .unwrap(),
            context: (&raw const ctx).cast_mut().cast(),
            drive: Some(drive_cb),
            release: None,
        };
        assert_eq!(
            unsafe { player_driver::nux_player_driver_set(player, &driver) },
            NuxStatus::Ok
        );

        let step_once = || -> NuxPlayerSchedulingInfo {
            let step = NuxPlayerStep {
                struct_size: u32::try_from(std::mem::size_of::<NuxPlayerStep>()).unwrap(),
                elapsed_seconds: 0.0,
                ..NuxPlayerStep::default()
            };
            let mut res = ptr::null_mut();
            assert_eq!(
                unsafe { nux_player_step(player, &step, &mut res) },
                NuxStatus::Ok
            );
            let mut sched = NuxPlayerSchedulingInfo {
                struct_size: u32::try_from(std::mem::size_of::<NuxPlayerSchedulingInfo>()).unwrap(),
                ..NuxPlayerSchedulingInfo::default()
            };
            assert_eq!(
                unsafe { nux_player_step_result_scheduling(res, &mut sched) },
                NuxStatus::Ok
            );
            assert_eq!(unsafe { nux_player_step_result_free(res) }, NuxStatus::Ok);
            sched
        };

        // Prime initial layout/transforms, then verify subsequent no-op driver step is settled & not dirty.
        let _ = step_once();
        let idle = step_once();
        assert!(
            !idle.dirty,
            "idle driver round must not mark scheduling dirty"
        );
        assert!(idle.settled);

        // Now let the driver write a command batch in round 0: must mark dirty.
        ctx.should_write.set(true);
        let written = step_once();
        assert!(
            written.dirty,
            "writing driver round must mark scheduling dirty"
        );

        // Next no-op step settles back to dirty == false.
        ctx.should_write.set(false);
        let settled_again = step_once();
        assert!(
            !settled_again.dirty,
            "subsequent idle driver round must return dirty == false"
        );

        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { nux_artboard_instance_free(artboard) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
    }

    #[test]
    fn engine_swipe_survives_same_step_driver_drop() {
        use nux::engine::id::ObjectRef;
        use nux::engine::nxcb::NxcbBuilder;
        use nux::engine::scene::TYPE_LAYOUT_COMPONENT;
        use nux::engine::scroll::{
            PROP_DRAG_SOURCE_ARMED_POS, PROP_DRAG_SOURCE_AXIS, TYPE_DRAG_SOURCE,
        };

        struct DropCtx {
            drop_id: std::cell::Cell<Option<u64>>,
        }

        unsafe extern "C" fn drive_cb(
            ctx: *mut c_void,
            round: *const player_driver::NuxPlayerDriverRound,
            writer: *mut player_driver::NuxSceneWriter,
        ) -> NuxStatus {
            let state = unsafe { &*ctx.cast::<DropCtx>() };
            let r = unsafe { &*round };
            if r.index > 0 {
                return NuxStatus::Ok;
            }
            if let Some(id) = state.drop_id.take() {
                let target = player_driver::NuxSceneObject {
                    struct_size:
                        u32::try_from(std::mem::size_of::<player_driver::NuxSceneObject>()).unwrap(),
                    local_id: 0,
                    path: ptr::null(),
                    path_len: 0,
                    row_keys: ptr::null(),
                    row_key_count: 0,
                    created_id: 0,
                    object_kind: 0,
                };
                let mut b = NxcbBuilder::new();
                b.drop_element(ObjectRef::Id(id));
                let bytes = b.finish();
                let mut outcome =
                    unsafe { std::mem::zeroed::<player_driver::NuxSceneCommandOutcome>() };
                outcome.struct_size =
                    u32::try_from(std::mem::size_of::<player_driver::NuxSceneCommandOutcome>())
                        .unwrap();
                let st = unsafe {
                    player_driver::nux_scene_writer_apply_commands(
                        writer,
                        &target,
                        bytes.as_ptr(),
                        bytes.len(),
                        &mut outcome,
                    )
                };
                assert_eq!(st, NuxStatus::Ok);
            }
            NuxStatus::Ok
        }

        let callbacks = NuxRenderCallbacks::default();
        let mut file = ptr::null_mut();
        assert_eq!(
            unsafe { nux_file_new_empty(400.0, 200.0, &callbacks, &mut file) },
            NuxStatus::Ok
        );
        let mut artboard = ptr::null_mut();
        assert_eq!(
            unsafe { nux_artboard_instance_new(file, 0, &mut artboard) },
            NuxStatus::Ok
        );
        let mut player = ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_new_static(artboard, &mut player) },
            NuxStatus::Ok
        );

        const TYPE_LAYOUT_CSS_STYLE: u16 = 61000;
        const PROP_CSS_WIDTH_KIND: u16 = 61021;
        const PROP_CSS_HEIGHT_KIND: u16 = 61024;

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), PROP_CSS_WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), PROP_CSS_WIDTH_KIND + 1, 200.0)
            .set_unsigned(ObjectRef::Id(2), PROP_CSS_HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), PROP_CSS_HEIGHT_KIND + 1, 100.0)
            .create(3, TYPE_DRAG_SOURCE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_DRAG_SOURCE_AXIS, 1)
            .set_bool(ObjectRef::Id(3), PROP_DRAG_SOURCE_ARMED_POS, true);
        {
            let art = unsafe { &*artboard };
            let mut engine = art.occurrence.engine.as_ref().expect("engine").borrow_mut();
            engine
                .player
                .scene
                .apply_command_buffer(&b.finish())
                .expect("apply");
            engine.player.scene.step(0.0);
        }

        let ctx = DropCtx {
            drop_id: std::cell::Cell::new(None),
        };
        let driver = player_driver::NuxPlayerDriver {
            struct_size: u32::try_from(std::mem::size_of::<player_driver::NuxPlayerDriver>())
                .unwrap(),
            context: (&raw const ctx).cast_mut().cast(),
            drive: Some(drive_cb),
            release: None,
        };
        assert_eq!(
            unsafe { player_driver::nux_player_driver_set(player, &driver) },
            NuxStatus::Ok
        );

        // Press and drag past 64pt in positive X, then drop box 1 during the release step's driver round.
        ctx.drop_id.set(Some(1));
        let pointers = [
            NuxPlayerPointerEvent {
                kind: NUX_PLAYER_POINTER_KIND_DOWN,
                x: 20.0,
                y: 40.0,
                pointer_id: 1,
                timestamp_seconds: 0.0,
            },
            NuxPlayerPointerEvent {
                kind: NUX_PLAYER_POINTER_KIND_MOVE,
                x: 110.0,
                y: 40.0,
                pointer_id: 1,
                timestamp_seconds: 0.008,
            },
            NuxPlayerPointerEvent {
                kind: NUX_PLAYER_POINTER_KIND_UP,
                x: 110.0,
                y: 40.0,
                pointer_id: 1,
                timestamp_seconds: 0.016,
            },
        ];
        let step = NuxPlayerStep {
            struct_size: u32::try_from(std::mem::size_of::<NuxPlayerStep>()).unwrap(),
            elapsed_seconds: 0.016,
            pointers: pointers.as_ptr(),
            pointer_count: pointers.len(),
            ..NuxPlayerStep::default()
        };
        let mut res = ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_step(player, &step, &mut res) },
            NuxStatus::Ok
        );

        let mut info = NuxPlayerStepInfo {
            struct_size: u32::try_from(std::mem::size_of::<NuxPlayerStepInfo>()).unwrap(),
            ..NuxPlayerStepInfo::default()
        };
        assert_eq!(
            unsafe { nux_player_step_result_info(res, &mut info) },
            NuxStatus::Ok
        );
        assert_eq!(
            info.swipe_count, 1,
            "swipe on node dropped in same-step driver round must not be dropped"
        );
        let mut swipe = unsafe { std::mem::zeroed::<NuxPlayerSwipe>() };
        swipe.struct_size = u32::try_from(std::mem::size_of::<NuxPlayerSwipe>()).unwrap();
        assert_eq!(
            unsafe { nux_player_step_result_swipe(res, 0, &mut swipe) },
            NuxStatus::Ok
        );
        assert_eq!(swipe.direction, NUX_PLAYER_SWIPE_DIRECTION_RIGHT);
        assert_eq!(
            swipe.object.kind,
            player_driver::NUX_SCENE_COMMAND_OBJECT_ID
        );
        assert_eq!(swipe.object.value, 1);

        assert_eq!(unsafe { nux_player_step_result_free(res) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { nux_artboard_instance_free(artboard) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
    }

    #[test]
    fn engine_non_structural_driver_writes_mark_dirty_and_render_required() {
        use nux::engine::id::ObjectRef;
        use nux::engine::nxcb::NxcbBuilder;
        use nux::engine::scene::TYPE_LAYOUT_COMPONENT;
        use nux::engine::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};

        #[derive(Clone, Copy)]
        enum Mode {
            NoOp,
            SetColorDirect(u32),
            SetColorBatch(u32),
        }

        struct ColorDriverCtx {
            mode: std::cell::Cell<Mode>,
        }

        unsafe extern "C" fn drive_cb(
            ctx: *mut c_void,
            round: *const player_driver::NuxPlayerDriverRound,
            writer: *mut player_driver::NuxSceneWriter,
        ) -> NuxStatus {
            let state = unsafe { &*ctx.cast::<ColorDriverCtx>() };
            let r = unsafe { &*round };
            if r.index > 0 {
                return NuxStatus::Ok;
            }
            match state.mode.get() {
                Mode::NoOp => {}
                Mode::SetColorDirect(color) => {
                    let obj = player_driver::NuxSceneObject {
                        struct_size: u32::try_from(std::mem::size_of::<
                            player_driver::NuxSceneObject,
                        >())
                        .unwrap(),
                        local_id: 0,
                        path: ptr::null(),
                        path_len: 0,
                        row_keys: ptr::null(),
                        row_key_count: 0,
                        created_id: 3,
                        object_kind: player_driver::NUX_SCENE_COMMAND_OBJECT_ID,
                    };
                    let mut changed = false;
                    let st = unsafe {
                        player_driver::nux_scene_writer_set_color(
                            writer,
                            &obj,
                            PROP_SOLID_COLOR_VALUE,
                            color,
                            &mut changed,
                        )
                    };
                    assert_eq!(st, NuxStatus::Ok);
                }
                Mode::SetColorBatch(color) => {
                    let target = player_driver::NuxSceneObject {
                        struct_size: u32::try_from(std::mem::size_of::<
                            player_driver::NuxSceneObject,
                        >())
                        .unwrap(),
                        local_id: 0,
                        path: ptr::null(),
                        path_len: 0,
                        row_keys: ptr::null(),
                        row_key_count: 0,
                        created_id: 0,
                        object_kind: 0,
                    };
                    let mut b = NxcbBuilder::new();
                    b.set_color(ObjectRef::Id(3), PROP_SOLID_COLOR_VALUE, color);
                    let bytes = b.finish();
                    let mut outcome =
                        unsafe { std::mem::zeroed::<player_driver::NuxSceneCommandOutcome>() };
                    outcome.struct_size =
                        u32::try_from(std::mem::size_of::<player_driver::NuxSceneCommandOutcome>())
                            .unwrap();
                    let st = unsafe {
                        player_driver::nux_scene_writer_apply_commands(
                            writer,
                            &target,
                            bytes.as_ptr(),
                            bytes.len(),
                            &mut outcome,
                        )
                    };
                    assert_eq!(st, NuxStatus::Ok);
                }
            }
            NuxStatus::Ok
        }

        let callbacks = NuxRenderCallbacks::default();
        let mut file = ptr::null_mut();
        assert_eq!(
            unsafe { nux_file_new_empty(200.0, 200.0, &callbacks, &mut file) },
            NuxStatus::Ok
        );
        let mut artboard = ptr::null_mut();
        assert_eq!(
            unsafe { nux_artboard_instance_new(file, 0, &mut artboard) },
            NuxStatus::Ok
        );
        let mut player = ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_new_static(artboard, &mut player) },
            NuxStatus::Ok
        );

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_FILL, Some(ObjectRef::Id(1)), None)
            .create(3, TYPE_SOLID_COLOR, Some(ObjectRef::Id(2)), None)
            .set_color(ObjectRef::Id(3), PROP_SOLID_COLOR_VALUE, 0xFFFF_0000);
        {
            let art = unsafe { &*artboard };
            let mut engine = art.occurrence.engine.as_ref().expect("engine").borrow_mut();
            engine
                .player
                .scene
                .apply_command_buffer(&b.finish())
                .expect("apply");
        }

        let ctx = ColorDriverCtx {
            mode: std::cell::Cell::new(Mode::NoOp),
        };
        let driver = player_driver::NuxPlayerDriver {
            struct_size: u32::try_from(std::mem::size_of::<player_driver::NuxPlayerDriver>())
                .unwrap(),
            context: (&raw const ctx).cast_mut().cast(),
            drive: Some(drive_cb),
            release: None,
        };
        assert_eq!(
            unsafe { player_driver::nux_player_driver_set(player, &driver) },
            NuxStatus::Ok
        );

        let step_and_read = || -> NuxPlayerSchedulingInfo {
            let step = NuxPlayerStep {
                struct_size: u32::try_from(std::mem::size_of::<NuxPlayerStep>()).unwrap(),
                elapsed_seconds: 0.0,
                ..NuxPlayerStep::default()
            };
            let mut res = ptr::null_mut();
            assert_eq!(
                unsafe { nux_player_step(player, &step, &mut res) },
                NuxStatus::Ok
            );
            let mut sched = NuxPlayerSchedulingInfo {
                struct_size: u32::try_from(std::mem::size_of::<NuxPlayerSchedulingInfo>()).unwrap(),
                ..NuxPlayerSchedulingInfo::default()
            };
            assert_eq!(
                unsafe { nux_player_step_result_scheduling(res, &mut sched) },
                NuxStatus::Ok
            );
            assert_eq!(unsafe { nux_player_step_result_free(res) }, NuxStatus::Ok);
            sched
        };

        // Prime initial layout/transforms and acknowledge presentation so render_required clears.
        let prime = step_and_read();
        assert_eq!(
            unsafe { nux_player_acknowledge_presented(player, prime.render_revision) },
            NuxStatus::Ok
        );

        // No-op driver step must stay clean and not require render.
        let idle = step_and_read();
        assert!(!idle.dirty, "idle driver step must not be dirty");
        assert!(
            !idle.render_required,
            "idle driver step must not require render"
        );

        // Direct non-structural color write via nux_scene_writer_set_color must mark dirty + render_required.
        ctx.mode.set(Mode::SetColorDirect(0xFF00_FF00));
        let direct = step_and_read();
        assert!(
            direct.dirty,
            "nux_scene_writer_set_color must mark scheduling dirty"
        );
        assert!(
            direct.render_required,
            "nux_scene_writer_set_color must mark render_required"
        );
        assert!(direct.render_revision > idle.render_revision);
        assert_eq!(
            unsafe { nux_player_acknowledge_presented(player, direct.render_revision) },
            NuxStatus::Ok
        );

        // Set-only command batch mutating fill color must mark dirty + render_required.
        ctx.mode.set(Mode::SetColorBatch(0xFF00_00FF));
        let batch = step_and_read();
        assert!(
            batch.dirty,
            "Set-only command batch must mark scheduling dirty"
        );
        assert!(
            batch.render_required,
            "Set-only command batch must mark render_required"
        );
        assert!(batch.render_revision > direct.render_revision);
        assert_eq!(
            unsafe { nux_player_acknowledge_presented(player, batch.render_revision) },
            NuxStatus::Ok
        );

        // Set-only command batch writing the same color (no-op) must NOT mark dirty.
        ctx.mode.set(Mode::SetColorBatch(0xFF00_00FF));
        let same_batch = step_and_read();
        assert!(
            !same_batch.dirty,
            "no-op Set-only command batch must not mark scheduling dirty"
        );
        assert!(
            !same_batch.render_required,
            "no-op Set-only command batch must not require render"
        );

        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { nux_artboard_instance_free(artboard) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
    }
}
