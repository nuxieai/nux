//! Android/Vulkan extension: CPU export and GPU window presentation share
//! the same retained factory, handle admission and deferred scene recording.

use super::{
    DeferredOwnerLease, HandleKind, NuxCapiResult, NuxFile, NuxPlayer, NuxStatus,
    PendingHandlePublication, RendererDomain, RendererDomainBinding, enter_handle,
    enter_occurrence, ffi_guard, ffi_guard_with_handle_result, ffi_guard_with_result,
    publish_result, register_handle, remove_handle,
};
use nux::PersistentFactory;
use nux::render_api::Mat2D;
#[cfg(test)]
use nux_renderer::RenderMode;
use nux_renderer::deferred::cmd::deferred_replayer::take_frame;
use nux_renderer::{NativeVulkanFactory, RendererError, VideoFrameGeometry};
use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

mod deferred;
use deferred::{AndroidVulkanFactory, AndroidVulkanFrameSink};

pub type NuxAndroidVulkanRendererFit = u32;
/// Preserve authored artboard coordinates without applying a viewport fit.
pub const NUX_ANDROID_VULKAN_RENDERER_FIT_NONE: NuxAndroidVulkanRendererFit = 0;
/// Uniformly scale and center the authored artboard inside the output frame.
pub const NUX_ANDROID_VULKAN_RENDERER_FIT_CONTAIN_CENTER: NuxAndroidVulkanRendererFit = 1;
/// Draw with Rive's centered layout fit at `layout_scale_factor`.
/// Set the player's layout size to the surface size divided by that scale,
/// then step by zero before the first draw and after each size change.
pub const NUX_ANDROID_VULKAN_RENDERER_FIT_LAYOUT: NuxAndroidVulkanRendererFit = 2;

pub type NuxAndroidVulkanPixelFormat = u32;
/// Tightly packed, top-row-first RGBA8 UNORM with premultiplied alpha.
pub const NUX_ANDROID_VULKAN_PIXEL_FORMAT_RGBA8_PREMULTIPLIED: NuxAndroidVulkanPixelFormat = 1;

struct PendingPresentation {
    occurrence: Rc<super::ArtboardOccurrence>,
    revision: u64,
}

impl PendingPresentation {
    #[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
    fn complete(self) -> Result<(), ApiFailure> {
        self.occurrence
            .refresh_bound_view_model_invalidation()
            .map_err(|status| ApiFailure::new(status, "pending occurrence revision overflowed"))?;
        // Completion names the submitted revision, never a later phase/input
        // write. Leave a newer revision dirty so it receives its own frame.
        if self.occurrence.render_revision.get() == self.revision {
            self.occurrence
                .acknowledge_presented(self.revision)
                .map_err(|status| {
                    ApiFailure::new(status, "pending occurrence acknowledgement failed")
                })?;
        }
        Ok(())
    }
}

enum RenderDelivery {
    Undelivered,
    Completed,
    Submitted,
}

struct AndroidVulkanRendererState {
    pending: RefCell<Option<PendingPresentation>>,
    factory: PersistentFactory<AndroidVulkanFactory>,
    pixel_width: u32,
    pixel_height: u32,
}

impl AndroidVulkanRendererState {
    fn validate_pending(&self, player: &NuxPlayer) -> Result<(), ApiFailure> {
        if let Some(pending) = self.pending.borrow().as_ref() {
            if !Rc::ptr_eq(&pending.occurrence, &player.artboard) {
                return Err(ApiFailure::new(
                    NuxStatus::HandleMismatch,
                    "pending surface frame belongs to another occurrence",
                ));
            }
        }
        Ok(())
    }

    fn complete_pending(&self, player: &NuxPlayer) -> Result<(), ApiFailure> {
        self.validate_pending(player)?;
        let pending = self.pending.borrow_mut().take().ok_or_else(|| {
            ApiFailure::new(
                NuxStatus::RuntimeError,
                "surface completion has no submitted occurrence",
            )
        })?;
        pending.complete()
    }

    fn discard_pending(&self) -> Result<(), ApiFailure> {
        #[cfg(target_os = "android")]
        self.factory
            .borrow()
            .native
            .borrow_mut()
            .drain_surface_frame()
            .map_err(renderer_failure)?;
        if self.pending.borrow_mut().take().is_some() {
            self.factory.borrow().drain_pending_destroys();
        }
        Ok(())
    }
}

impl Drop for AndroidVulkanRendererState {
    fn drop(&mut self) {
        // Keep the submitted occurrence alive until native work is drained.
        // Imported players may retain the factory after this renderer is freed.
        #[cfg(target_os = "android")]
        {
            let _ = self
                .factory
                .borrow()
                .native
                .borrow_mut()
                .detach_android_surface();
        }
        self.pending.get_mut().take();
    }
}

/// Vulkan renderer with CPU export and optional Android surface presentation.
/// The handle and every CPU frame are affine to the thread that created them.
pub struct NuxAndroidVulkanRenderer {
    state: RefCell<AndroidVulkanRendererState>,
    domain: Arc<RendererDomain>,
}

/// Construct an empty CSS-mode file in this renderer's retained Vulkan factory
/// domain, with one default artboard ("main") and one default state machine
/// ("main") and without importing `.riv` scene bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_new_empty_android_vulkan(
    renderer: *mut NuxAndroidVulkanRenderer,
    width: f32,
    height: f32,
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
        let _renderer_call = match enter_handle(renderer, HandleKind::AndroidVulkanRenderer) {
            Ok(guard) => guard,
            Err(status) => {
                publish_result(out_result, status, "renderer handle is unavailable");
                return status;
            }
        };
        let Some(renderer) = (unsafe { renderer.as_ref() }) else {
            publish_result(out_result, NuxStatus::NullArgument, "renderer is null");
            return NuxStatus::NullArgument;
        };
        let state = match renderer.state.try_borrow() {
            Ok(state) => state,
            Err(_) => {
                publish_result(out_result, NuxStatus::ReentrantCall, "renderer is active");
                return NuxStatus::ReentrantCall;
            }
        };
        let factory = state.factory.clone();
        let destroy_drain = state.factory.borrow().destroy_drain_weak();
        let generation = renderer.domain.generation.load(Ordering::Relaxed);
        drop(state);
        match super::create_empty_file_with_factory(
            width,
            height,
            Box::new(factory),
            RendererDomainBinding::AndroidVulkan {
                domain: Arc::clone(&renderer.domain),
                generation,
                owner_lease: DeferredOwnerLease::new(destroy_drain),
            },
        ) {
            Ok(file) => {
                let handle = Box::into_raw(Box::new(file));
                register_handle(handle, HandleKind::File, thread::current().id());
                unsafe {
                    *out_file = handle;
                }
                publish_result(out_result, NuxStatus::Ok, "");
                NuxStatus::Ok
            }
            Err(status) => {
                publish_result(
                    out_result,
                    status,
                    "empty Vulkan file dimensions are invalid",
                );
                status
            }
        }
    })
}

/// Owned frame pixels returned by the Android Vulkan renderer.
///
/// `data` exposes tightly packed, top-row-first RGBA8 UNORM bytes with
/// premultiplied alpha. Its borrowed pointer remains valid until `_free`.
pub struct NuxAndroidVulkanFrame {
    pixels: Box<[u8]>,
    width: u32,
    height: u32,
    row_stride_bytes: u32,
}

static NEXT_ANDROID_VULKAN_RENDERER_DOMAIN_ID: AtomicU64 = AtomicU64::new(1);

fn allocate_renderer_domain() -> Result<Arc<RendererDomain>, ApiFailure> {
    let id = NEXT_ANDROID_VULKAN_RENDERER_DOMAIN_ID
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .map_err(|_| {
            ApiFailure::new(
                NuxStatus::RuntimeError,
                "renderer domain identity space is exhausted",
            )
        })?;
    Ok(Arc::new(RendererDomain {
        id,
        generation: AtomicU64::new(1),
    }))
}

#[derive(Debug)]
struct ApiFailure {
    status: NuxStatus,
    message: String,
}

impl ApiFailure {
    fn new(status: NuxStatus, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

fn renderer_failure(error: RendererError) -> ApiFailure {
    let status = if matches!(error, RendererError::InvalidTextureExtent { .. }) {
        NuxStatus::InvalidArgument
    } else {
        NuxStatus::RuntimeError
    };
    ApiFailure::new(status, error.to_string())
}

// Unsupported attachment is a capability result, not a swallowed driver error.
fn surface_attachment(result: Result<(), RendererError>) -> Result<bool, ApiFailure> {
    match result {
        Ok(()) => Ok(true),
        Err(RendererError::Unsupported(_)) => Ok(false),
        Err(error) => Err(renderer_failure(error)),
    }
}

fn with_result(
    out_result: *mut *mut NuxCapiResult,
    body: impl FnOnce() -> Result<(), ApiFailure>,
) -> NuxStatus {
    ffi_guard_with_result(out_result, || {
        if out_result.is_null() {
            return NuxStatus::NullArgument;
        }
        match body() {
            Ok(()) => {
                publish_result(out_result, NuxStatus::Ok, "");
                NuxStatus::Ok
            }
            Err(failure) => {
                publish_result(out_result, failure.status, failure.message);
                failure.status
            }
        }
    })
}

fn publish_optional_failure(out_result: *mut *mut NuxCapiResult, failure: ApiFailure) -> NuxStatus {
    if !out_result.is_null() {
        publish_result(out_result, failure.status, &failure.message);
    }
    failure.status
}

fn validate_extent(pixel_width: u32, pixel_height: u32) -> Result<(), ApiFailure> {
    if pixel_width == 0 || pixel_height == 0 {
        return Err(ApiFailure::new(
            NuxStatus::InvalidArgument,
            "Vulkan frame extent must be non-zero",
        ));
    }
    Ok(())
}

fn centered_contain_transform(
    bounds: (f32, f32, f32, f32),
    viewport: (u32, u32),
) -> Result<Mat2D, ApiFailure> {
    let (x, y, width, height) = bounds;
    let (viewport_width, viewport_height) = viewport;
    if !x.is_finite()
        || !y.is_finite()
        || !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
        || viewport_width == 0
        || viewport_height == 0
    {
        return Err(ApiFailure::new(
            NuxStatus::InvalidArgument,
            "artboard bounds and renderer dimensions must be finite and positive",
        ));
    }
    let scale = (viewport_width as f32 / width).min(viewport_height as f32 / height);
    if !scale.is_finite() || scale <= 0.0 {
        return Err(ApiFailure::new(
            NuxStatus::InvalidArgument,
            "artboard fit scale must be finite and positive",
        ));
    }
    let offset_x = (viewport_width as f32 - width * scale) * 0.5 - x * scale;
    let offset_y = (viewport_height as f32 - height * scale) * 0.5 - y * scale;
    if !offset_x.is_finite() || !offset_y.is_finite() {
        return Err(ApiFailure::new(
            NuxStatus::InvalidArgument,
            "artboard fit translation must be finite",
        ));
    }
    Ok(Mat2D([scale, 0.0, 0.0, scale, offset_x, offset_y]))
}

/// Vulkan `VkPipelineCacheHeaderVersionOne` is required to have `headerSize == 32`
/// (`VUID-VkPipelineCacheHeaderVersionOne-headerSize-04967`). Rejecting seeds with
/// shorter buffers or any other declared header size prevents malformed persisted
/// blobs from reaching `vkCreatePipelineCache`.
const VK_PIPELINE_CACHE_HEADER_V1_SIZE: usize = 32;

fn sanitize_vk_pipeline_cache_seed(cache: &[u8]) -> &[u8] {
    let Some(header_size_bytes) = cache
        .get(0..4)
        .filter(|_| cache.len() >= VK_PIPELINE_CACHE_HEADER_V1_SIZE)
    else {
        return &[];
    };
    let Ok(header_size_array): Result<[u8; 4], _> = header_size_bytes.try_into() else {
        return &[];
    };
    let header_size = u32::from_ne_bytes(header_size_array) as usize;
    if header_size == VK_PIPELINE_CACHE_HEADER_V1_SIZE {
        cache
    } else {
        &[]
    }
}

fn create_android_vulkan_renderer(
    pixel_width: u32,
    pixel_height: u32,
    cache_bytes: *const u8,
    cache_len: usize,
    out_renderer: *mut *mut NuxAndroidVulkanRenderer,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    ffi_guard_with_handle_result(
        out_renderer,
        out_result,
        HandleKind::AndroidVulkanRenderer,
        || {
            if out_result.is_null() {
                return NuxStatus::NullArgument;
            }
            if out_renderer.is_null() {
                publish_result(out_result, NuxStatus::NullArgument, "out_renderer is null");
                return NuxStatus::NullArgument;
            }
            if let Err(failure) = validate_extent(pixel_width, pixel_height) {
                publish_result(out_result, failure.status, failure.message);
                return failure.status;
            }
            let cache = match unsafe { super::borrowed_byte_slice(cache_bytes, cache_len) } {
                Ok(slice) => slice,
                Err(status) => {
                    let message = if status == NuxStatus::NullArgument {
                        "cache_bytes is null with non-zero cache_len"
                    } else {
                        "cache_len exceeds isize::MAX"
                    };
                    publish_result(out_result, status, message);
                    return status;
                }
            };
            let domain = match allocate_renderer_domain() {
                Ok(domain) => domain,
                Err(failure) => {
                    publish_result(out_result, failure.status, failure.message);
                    return failure.status;
                }
            };
            let factory = match NativeVulkanFactory::new_with_pipeline_cache(
                pixel_width,
                pixel_height,
                sanitize_vk_pipeline_cache_seed(cache),
            ) {
                Ok(factory) => factory,
                Err(error) => {
                    let failure = renderer_failure(error);
                    publish_result(out_result, failure.status, failure.message);
                    return failure.status;
                }
            };
            let pending = PendingHandlePublication::new(
                NuxAndroidVulkanRenderer {
                    state: RefCell::new(AndroidVulkanRendererState {
                        pending: RefCell::new(None),
                        factory: PersistentFactory::new(AndroidVulkanFactory::new(factory)),
                        pixel_width,
                        pixel_height,
                    }),
                    domain,
                },
                HandleKind::AndroidVulkanRenderer,
            );
            register_handle(
                pending.handle,
                HandleKind::AndroidVulkanRenderer,
                thread::current().id(),
            );
            unsafe { *out_renderer = pending.finish() };
            publish_result(out_result, NuxStatus::Ok, "");
            NuxStatus::Ok
        },
    )
}

/// Creates a headless Vulkan renderer at the requested pixel extent.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_renderer_new_android_vulkan(
    pixel_width: u32,
    pixel_height: u32,
    out_renderer: *mut *mut NuxAndroidVulkanRenderer,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    create_android_vulkan_renderer(
        pixel_width,
        pixel_height,
        ptr::null(),
        0,
        out_renderer,
        out_result,
    )
}

/// Creates a headless Vulkan renderer at the requested pixel extent, seeding
/// its `VkPipelineCache` with unmodified bytes previously exported by
/// `nux_renderer_android_vulkan_pipeline_cache_copy`.
///
/// Incompatible cache headers (from a different Vulkan device, driver, or
/// cache header version) or buffers shorter than the Vulkan cache header are
/// discarded and an empty cache is created. Callers persisting cache bytes to
/// disk should ensure atomic, integrity-checked storage because Vulkan header
/// validation verifies device/driver identity rather than payload checksums.
/// Passing `NULL` with `cache_len == 0` is equivalent to
/// `nux_renderer_new_android_vulkan`; passing `NULL` with `cache_len != 0`
/// fails with `NUX_STATUS_NULL_ARGUMENT`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_renderer_new_android_vulkan_with_cache(
    pixel_width: u32,
    pixel_height: u32,
    cache_bytes: *const u8,
    cache_len: usize,
    out_renderer: *mut *mut NuxAndroidVulkanRenderer,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    create_android_vulkan_renderer(
        pixel_width,
        pixel_height,
        cache_bytes,
        cache_len,
        out_renderer,
        out_result,
    )
}

/// Copies the renderer's `VkPipelineCache` bytes for persistence across runs.
///
/// Always writes the required byte length to `*out_len` (0 if the Vulkan
/// driver does not expose a pipeline cache). Pass `out_buf == NULL` with
/// `capacity == 0` to query the required byte length (`NUX_STATUS_OK`).
/// Passing `out_buf == NULL` with `capacity != 0` returns
/// `NUX_STATUS_NULL_ARGUMENT`. If `out_buf` is non-null and
/// `capacity < *out_len`, returns `NUX_STATUS_LIMIT_EXCEEDED` without copying
/// partial data while leaving the required byte length in `*out_len`.
/// Returns `NUX_STATUS_RUNTIME_ERROR` if the Vulkan driver reports a read
/// failure while exporting a non-empty cache.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_renderer_android_vulkan_pipeline_cache_copy(
    renderer: *const NuxAndroidVulkanRenderer,
    out_buf: *mut u8,
    capacity: usize,
    out_len: *mut usize,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    with_result(out_result, || {
        if out_len.is_null() {
            return Err(ApiFailure::new(NuxStatus::NullArgument, "out_len is null"));
        }
        if out_len.cast::<c_void>() == out_result.cast::<c_void>() {
            return Err(ApiFailure::new(
                NuxStatus::InvalidArgument,
                "out_len aliases out_result",
            ));
        }
        unsafe { *out_len = 0 };
        if out_buf.is_null() && capacity != 0 {
            return Err(ApiFailure::new(
                NuxStatus::NullArgument,
                "out_buf is null with non-zero capacity",
            ));
        }
        if capacity > isize::MAX as usize {
            return Err(ApiFailure::new(
                NuxStatus::InvalidArgument,
                "capacity exceeds isize::MAX",
            ));
        }
        let _renderer_call = enter_handle(renderer, HandleKind::AndroidVulkanRenderer)
            .map_err(|status| ApiFailure::new(status, "renderer handle is unavailable"))?;
        let renderer = unsafe { renderer.as_ref() }
            .ok_or_else(|| ApiFailure::new(NuxStatus::NullArgument, "renderer is null"))?;
        let state = renderer
            .state
            .try_borrow()
            .map_err(|_| ApiFailure::new(NuxStatus::ReentrantCall, "renderer is active"))?;
        if out_buf.is_null() {
            let size = state
                .factory
                .borrow()
                .native
                .borrow()
                .try_pipeline_cache_data_size()
                .map_err(renderer_failure)?;
            unsafe { *out_len = size };
            return Ok(());
        }
        let data = match state
            .factory
            .borrow()
            .native
            .borrow()
            .try_pipeline_cache_data_up_to(capacity)
        {
            Ok(Ok(data)) => data,
            Ok(Err(required_len)) => {
                unsafe { *out_len = required_len };
                return Err(ApiFailure::new(
                    NuxStatus::LimitExceeded,
                    "pipeline cache buffer capacity is smaller than cache size",
                ));
            }
            Err((last_size, error)) => {
                unsafe { *out_len = last_size };
                return Err(renderer_failure(error));
            }
        };
        unsafe { *out_len = data.len() };
        if !data.is_empty() {
            unsafe { ptr::copy_nonoverlapping(data.as_ptr(), out_buf, data.len()) };
        }
        Ok(())
    })
}

/// Recreates the headless target at a new non-zero extent. The durable domain
/// and generation are retained, so players already bound to this renderer
/// continue to render without an explicit reset.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_renderer_android_vulkan_resize(
    renderer: *mut NuxAndroidVulkanRenderer,
    pixel_width: u32,
    pixel_height: u32,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    with_result(out_result, || {
        validate_extent(pixel_width, pixel_height)?;
        let _renderer_call = enter_handle(renderer, HandleKind::AndroidVulkanRenderer)
            .map_err(|status| ApiFailure::new(status, "renderer handle is unavailable"))?;
        let renderer = unsafe { renderer.as_ref() }
            .ok_or_else(|| ApiFailure::new(NuxStatus::NullArgument, "renderer is null"))?;
        let mut state = renderer
            .state
            .try_borrow_mut()
            .map_err(|_| ApiFailure::new(NuxStatus::ReentrantCall, "renderer is active"))?;
        state.discard_pending()?;
        state
            .factory
            .borrow_mut()
            .resize(pixel_width, pixel_height)
            .map_err(renderer_failure)?;
        state.pixel_width = pixel_width;
        state.pixel_height = pixel_height;
        Ok(())
    })
}

// Keep handle/domain admission, recording, replay and revision acknowledgement
// identical for CPU export and Android presentation. The completion callback
// decides whether an output was actually delivered before acknowledging it.
fn with_rendered_player<T>(
    renderer: *mut NuxAndroidVulkanRenderer,
    player: *mut NuxPlayer,
    clear_color: u32,
    fit: NuxAndroidVulkanRendererFit,
    layout_scale_factor: f32,
    admit: impl FnOnce(&AndroidVulkanRendererState, &NuxPlayer) -> Result<Option<T>, ApiFailure>,
    complete: impl FnOnce(
        AndroidVulkanFrameSink,
        &AndroidVulkanRendererState,
    ) -> Result<(T, RenderDelivery), ApiFailure>,
) -> Result<T, ApiFailure> {
    if fit != NUX_ANDROID_VULKAN_RENDERER_FIT_NONE
        && fit != NUX_ANDROID_VULKAN_RENDERER_FIT_CONTAIN_CENTER
        && fit != NUX_ANDROID_VULKAN_RENDERER_FIT_LAYOUT
    {
        return Err(ApiFailure::new(
            NuxStatus::InvalidArgument,
            "unknown Android Vulkan renderer fit",
        ));
    }
    if fit == NUX_ANDROID_VULKAN_RENDERER_FIT_LAYOUT
        && (!layout_scale_factor.is_finite() || layout_scale_factor <= 0.0)
    {
        return Err(ApiFailure::new(
            NuxStatus::InvalidArgument,
            "layout scale must be finite and positive",
        ));
    }
    let _renderer_call = enter_handle(renderer, HandleKind::AndroidVulkanRenderer)
        .map_err(|status| ApiFailure::new(status, "renderer handle is unavailable"))?;
    let _player_call = enter_handle(player, HandleKind::Player)
        .map_err(|status| ApiFailure::new(status, "player handle is unavailable"))?;
    let renderer_ref = unsafe { renderer.as_ref() }
        .ok_or_else(|| ApiFailure::new(NuxStatus::NullArgument, "renderer is null"))?;
    let player = unsafe { player.as_ref() }
        .ok_or_else(|| ApiFailure::new(NuxStatus::NullArgument, "player is null"))?;
    let _occurrence_call = enter_occurrence(&player.artboard)
        .map_err(|status| ApiFailure::new(status, "player occurrence is unavailable"))?;
    let state = renderer_ref
        .state
        .try_borrow_mut()
        .map_err(|_| ApiFailure::new(NuxStatus::ReentrantCall, "renderer is active"))?;

    let generation = renderer_ref.domain.generation.load(Ordering::Relaxed);
    match &player.artboard.renderer_domain {
        RendererDomainBinding::AndroidVulkan {
            domain: bound_domain,
            generation: bound_generation,
            ..
        } if bound_domain.id == renderer_ref.domain.id
            && Arc::ptr_eq(bound_domain, &renderer_ref.domain)
            && *bound_generation == generation => {}
        _ => {
            return Err(ApiFailure::new(
                NuxStatus::HandleMismatch,
                "player was not imported through this Vulkan renderer generation",
            ));
        }
    }

    if let Some(output) = admit(&state, player)? {
        return Ok(output);
    }

    if state.pending.borrow().is_some() {
        return Err(ApiFailure::new(
            NuxStatus::ReentrantCall,
            "surface frame is still pending",
        ));
    }
    player
        .artboard
        .refresh_bound_view_model_invalidation()
        .map_err(|status| ApiFailure::new(status, "player render revision overflowed"))?;
    let rendered_revision = player.artboard.render_revision.get();
    // Script callbacks allocate into the producer factory, so do
    // not hold its borrow while recording the artboard.
    let (mut session, replayer, native) = {
        let factory = state.factory.borrow();
        (
            factory.session.clone(),
            factory.replayer.clone(),
            factory.native.clone(),
        )
    };
    session
        .ore_context
        .borrow_mut()
        .setTarget(native.borrow().ore_target_desc());
    session.record_ore_replay_marker();
    let mut recording = session.make_screen_renderer(0);
    recording.save();
    if let Some(engine_cell) = player.artboard.engine.as_ref() {
        let mut engine = engine_cell.try_borrow_mut().map_err(|_| {
            ApiFailure::new(NuxStatus::ReentrantCall, "player occurrence is active")
        })?;
        let (w, h) = engine.player.layout_size();
        let bounds = (0.0, 0.0, w, h);
        let transform = if fit == NUX_ANDROID_VULKAN_RENDERER_FIT_CONTAIN_CENTER {
            Some(centered_contain_transform(
                bounds,
                (state.pixel_width, state.pixel_height),
            )?)
        } else if fit == NUX_ANDROID_VULKAN_RENDERER_FIT_LAYOUT {
            Some(
                super::renderer_layout::layout_transform(
                    bounds,
                    (state.pixel_width, state.pixel_height),
                    layout_scale_factor,
                )
                .map_err(|message| ApiFailure::new(NuxStatus::InvalidArgument, message))?,
            )
        } else {
            None
        };
        let pixel_ratio = transform
            .map(|t| t.0[0].hypot(t.0[1]).max(t.0[2].hypot(t.0[3])))
            .filter(|s| s.is_finite() && *s > 0.0)
            .unwrap_or(1.0);
        // Sync the effective surface pixel ratio before drawing so offscreen
        // targets and `context:pixelRatio()` observe it immediately, while any
        // pending script `resize` callback runs on the next `nux_player_step`
        // (which advances `render_revision` itself). Do not invalidate the
        // occurrence after `acknowledge_presented`, or immediate post-present
        // semantic captures fail with `HandleMismatch`.
        let _ = engine.player.set_pixel_ratio(pixel_ratio);
        let screen_mat = transform.map_or(nux::render_api::Mat2D([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]), |t| t);
        engine.player.set_screen_target_context(Some(
            nux::engine::ScreenTargetContext {
                transform: screen_mat.0,
                width_px: state.pixel_width,
                height_px: state.pixel_height,
                clear_color,
            },
        ));
        if let Some(transform) = transform {
            recording.transform(transform);
        }
        engine.draw_with_renderer(recording.as_mut());
        engine.player.set_screen_target_context(None);
    } else {
        return Err(ApiFailure::new(
            NuxStatus::RuntimeError,
            "player occurrence has no nux-engine artboard",
        ));
    }
    recording.restore();
    drop(recording);
    let frame = take_frame(&mut session);
    let frame_commit_token = Arc::clone(&frame.frame_commit_token);
    let mut sink = AndroidVulkanFrameSink::new(native, clear_color)?;
    replayer.borrow_mut().replay_frame(&frame, &mut sink);
    let (output, delivered) = match complete(sink, &state) {
        Ok(result) => result,
        Err(error) => {
            frame_commit_token.mark_abandoned();
            return Err(error);
        }
    };
    if matches!(delivered, RenderDelivery::Submitted) {
        *state.pending.borrow_mut() = Some(PendingPresentation {
            occurrence: Rc::clone(&player.artboard),
            revision: rendered_revision,
        });
    }
    if matches!(delivered, RenderDelivery::Completed) {
        player
            .artboard
            .acknowledge_presented(rendered_revision)
            .map_err(|status| {
                ApiFailure::new(
                    status,
                    "presented player revision no longer matches the rendered occurrence",
                )
            })?;
    }
    Ok(output)
}

pub type NuxAndroidVulkanPresentation = u32;
pub const NUX_ANDROID_VULKAN_PRESENTATION_UNAVAILABLE: NuxAndroidVulkanPresentation = 0;
pub const NUX_ANDROID_VULKAN_PRESENTATION_PRESENTED: NuxAndroidVulkanPresentation = 1;
pub const NUX_ANDROID_VULKAN_PRESENTATION_SUBOPTIMAL: NuxAndroidVulkanPresentation = 2;
pub const NUX_ANDROID_VULKAN_PRESENTATION_REATTACH: NuxAndroidVulkanPresentation = 3;
/// Queued but not completed. Poll with the same occurrence without stepping.
pub const NUX_ANDROID_VULKAN_PRESENTATION_SUBMITTED: NuxAndroidVulkanPresentation = 4;

/// Attaches a live ANativeWindow on the renderer's owning thread. The caller must
/// exclude other graphics producers for this window. Vulkan retains a window
/// reference until detach, replacement or renderer destruction. The native alpha
/// flag must only be true when window composition guarantees premultiplied alpha.
/// Attachment preserves the renderer domain and adopts the reported surface extent.
/// out_attached is required and reset on entry. OK with false means the device or
/// surface lacks a required capability; no Vulkan surface remains attached and
/// headless rendering remains available. Other failures retain their error status.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_renderer_android_vulkan_attach_surface(
    renderer: *mut NuxAndroidVulkanRenderer,
    native_window: *mut std::ffi::c_void,
    pixel_width: u32,
    pixel_height: u32,
    native_premultiplied_alpha: bool,
    out_attached: *mut bool,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    with_result(out_result, || {
        if out_attached.is_null() {
            return Err(ApiFailure::new(
                NuxStatus::NullArgument,
                "out_attached is null",
            ));
        }
        unsafe { *out_attached = false };
        let window = std::ptr::NonNull::new(native_window)
            .ok_or_else(|| ApiFailure::new(NuxStatus::NullArgument, "native window is null"))?;
        validate_extent(pixel_width, pixel_height)?;
        let _call = enter_handle(renderer, HandleKind::AndroidVulkanRenderer)
            .map_err(|status| ApiFailure::new(status, "renderer handle is unavailable"))?;
        let renderer = unsafe { renderer.as_ref() }
            .ok_or_else(|| ApiFailure::new(NuxStatus::NullArgument, "renderer is null"))?;
        let mut state = renderer
            .state
            .try_borrow_mut()
            .map_err(|_| ApiFailure::new(NuxStatus::ReentrantCall, "renderer is active"))?;
        state.discard_pending()?;
        let extent = {
            let factory = state.factory.borrow();
            let mut native = factory.native.borrow_mut();
            let attached = surface_attachment(unsafe {
                native.attach_android_surface(
                    window,
                    pixel_width,
                    pixel_height,
                    native_premultiplied_alpha,
                )
            })?;
            if !attached {
                native.detach_android_surface().map_err(renderer_failure)?;
                return Ok(());
            }
            native.pixel_extent()
        };
        (state.pixel_width, state.pixel_height) = extent;
        {
            let factory = state.factory.borrow();
            factory
                .session
                .ore_context
                .borrow_mut()
                .setTarget(factory.native.borrow().ore_target_desc());
        }
        unsafe { *out_attached = true };
        Ok(())
    })
}

/// Drains and releases the attached Vulkan surface before the caller releases
/// its own ANativeWindow reference. The renderer and its imported players survive.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_renderer_android_vulkan_detach_surface(
    renderer: *mut NuxAndroidVulkanRenderer,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    with_result(out_result, || {
        let _call = enter_handle(renderer, HandleKind::AndroidVulkanRenderer)
            .map_err(|status| ApiFailure::new(status, "renderer handle is unavailable"))?;
        let renderer = unsafe { renderer.as_ref() }
            .ok_or_else(|| ApiFailure::new(NuxStatus::NullArgument, "renderer is null"))?;
        let state = renderer
            .state
            .try_borrow_mut()
            .map_err(|_| ApiFailure::new(NuxStatus::ReentrantCall, "renderer is active"))?;
        state.discard_pending()?;
        state.factory.borrow().drain_pending_destroys();
        state
            .factory
            .borrow()
            .native
            .borrow_mut()
            .detach_android_surface()
            .map_err(renderer_failure)
    })
}

/// Renders into the attached surface without CPU pixel readback. A successful
/// call writes PRESENTED, UNAVAILABLE, SUBOPTIMAL, REATTACH or SUBMITTED.
/// SUBMITTED retains the exact occurrence/revision; call again with that occurrence
/// to poll without stepping. A completing poll does not record another frame.
/// Phase/input writes remain dirty if newer than the completed revision. Only a delivered frame
/// acknowledges the player's rendered revision. SUBOPTIMAL and REATTACH require
/// reattachment; REATTACH did not deliver this frame and preserves the player.
/// Errors require caller recovery. out_result is optional and failure-only;
/// out_presentation is required and reset on entry.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_renderer_android_vulkan_present_player(
    renderer: *mut NuxAndroidVulkanRenderer,
    player: *mut NuxPlayer,
    clear_color: u32,
    fit: NuxAndroidVulkanRendererFit,
    layout_scale_factor: f32,
    out_presentation: *mut NuxAndroidVulkanPresentation,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    ffi_guard_with_result(out_result, || {
        let result = (|| -> Result<(), ApiFailure> {
            if out_presentation.is_null() {
                return Err(ApiFailure::new(
                    NuxStatus::NullArgument,
                    "out_presentation is null",
                ));
            }
            unsafe { *out_presentation = NUX_ANDROID_VULKAN_PRESENTATION_UNAVAILABLE };
            let outcome = with_rendered_player(
                renderer,
                player,
                clear_color,
                fit,
                layout_scale_factor,
                |state, player| {
                    state.validate_pending(player)?;
                    let factory = state.factory.borrow();
                    let admission = factory
                        .native
                        .borrow_mut()
                        .prepare_surface_frame()
                        .map_err(renderer_failure)?;
                    Ok(match admission {
                        nux_renderer::NativeVulkanSurfaceAdmission::Ready => None,
                        nux_renderer::NativeVulkanSurfaceAdmission::Submitted => {
                            Some(NUX_ANDROID_VULKAN_PRESENTATION_SUBMITTED)
                        }
                        nux_renderer::NativeVulkanSurfaceAdmission::Presented => {
                            state.complete_pending(player)?;
                            Some(NUX_ANDROID_VULKAN_PRESENTATION_PRESENTED)
                        }
                        nux_renderer::NativeVulkanSurfaceAdmission::Suboptimal => {
                            state.complete_pending(player)?;
                            Some(NUX_ANDROID_VULKAN_PRESENTATION_SUBOPTIMAL)
                        }
                        nux_renderer::NativeVulkanSurfaceAdmission::Unavailable => {
                            Some(NUX_ANDROID_VULKAN_PRESENTATION_UNAVAILABLE)
                        }
                        nux_renderer::NativeVulkanSurfaceAdmission::Reattach => {
                            state.pending.borrow_mut().take();
                            Some(NUX_ANDROID_VULKAN_PRESENTATION_REATTACH)
                        }
                    })
                },
                |sink, _state| {
                    let (outcome, delivered) = match sink.finish_and_present()? {
                        nux_renderer::NativeVulkanPresentation::Submitted => (
                            NUX_ANDROID_VULKAN_PRESENTATION_SUBMITTED,
                            RenderDelivery::Submitted,
                        ),
                        nux_renderer::NativeVulkanPresentation::Presented => (
                            NUX_ANDROID_VULKAN_PRESENTATION_PRESENTED,
                            RenderDelivery::Completed,
                        ),
                        nux_renderer::NativeVulkanPresentation::Suboptimal => (
                            NUX_ANDROID_VULKAN_PRESENTATION_SUBOPTIMAL,
                            RenderDelivery::Completed,
                        ),
                        nux_renderer::NativeVulkanPresentation::Reattach => (
                            NUX_ANDROID_VULKAN_PRESENTATION_REATTACH,
                            RenderDelivery::Undelivered,
                        ),
                        nux_renderer::NativeVulkanPresentation::Unavailable => (
                            NUX_ANDROID_VULKAN_PRESENTATION_UNAVAILABLE,
                            RenderDelivery::Undelivered,
                        ),
                    };
                    Ok((outcome, delivered))
                },
            )?;
            unsafe { *out_presentation = outcome };
            Ok(())
        })();
        match result {
            Ok(()) => NuxStatus::Ok,
            Err(failure) => publish_optional_failure(out_result, failure),
        }
    })
}

/// Renders a player into a newly owned CPU frame. `out_result` is optional and
/// failure-only: when supplied it stays NULL on success and owns a diagnostic
/// on failure.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_renderer_android_vulkan_render_player(
    renderer: *mut NuxAndroidVulkanRenderer,
    player: *mut NuxPlayer,
    clear_color: u32,
    fit: NuxAndroidVulkanRendererFit,
    layout_scale_factor: f32,
    out_frame: *mut *mut NuxAndroidVulkanFrame,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    ffi_guard_with_handle_result(
        out_frame,
        out_result,
        HandleKind::AndroidVulkanFrame,
        || {
            let result = (|| -> Result<(), ApiFailure> {
                if out_frame.is_null() {
                    return Err(ApiFailure::new(
                        NuxStatus::NullArgument,
                        "out_frame is null",
                    ));
                }
                with_rendered_player(
                    renderer,
                    player,
                    clear_color,
                    fit,
                    layout_scale_factor,
                    |state, _| {
                        state.discard_pending()?;
                        Ok(None)
                    },
                    |sink, state| {
                        let pixels = sink.finish()?;
                        let row_stride_bytes =
                            state.pixel_width.checked_mul(4).ok_or_else(|| {
                                ApiFailure::new(
                                    NuxStatus::RuntimeError,
                                    "frame row stride overflowed",
                                )
                            })?;
                        let expected_len = usize::try_from(
                            u64::from(row_stride_bytes)
                                .saturating_mul(u64::from(state.pixel_height)),
                        )
                        .map_err(|_| {
                            ApiFailure::new(NuxStatus::RuntimeError, "frame byte length overflowed")
                        })?;
                        if pixels.len() != expected_len {
                            return Err(ApiFailure::new(
                                NuxStatus::RuntimeError,
                                format!(
                                    "Vulkan readback returned {} bytes, expected {expected_len}",
                                    pixels.len()
                                ),
                            ));
                        }
                        let pending = PendingHandlePublication::new(
                            NuxAndroidVulkanFrame {
                                pixels: pixels.into_boxed_slice(),
                                width: state.pixel_width,
                                height: state.pixel_height,
                                row_stride_bytes,
                            },
                            HandleKind::AndroidVulkanFrame,
                        );
                        register_handle(
                            pending.handle,
                            HandleKind::AndroidVulkanFrame,
                            thread::current().id(),
                        );
                        unsafe { *out_frame = pending.finish() };
                        Ok(((), RenderDelivery::Completed))
                    },
                )
            })();
            match result {
                Ok(()) => NuxStatus::Ok,
                Err(failure) => publish_optional_failure(out_result, failure),
            }
        },
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_renderer_android_vulkan_free(
    renderer: *mut NuxAndroidVulkanRenderer,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if renderer.is_null() {
            return NuxStatus::Ok;
        }
        if let Err(status) = remove_handle(renderer, HandleKind::AndroidVulkanRenderer) {
            return status;
        }
        unsafe { drop(Box::from_raw(renderer)) };
        NuxStatus::Ok
    })
}

/// Returns a borrowed pointer to the frame's tightly packed RGBA8 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_android_vulkan_frame_data(
    frame: *const NuxAndroidVulkanFrame,
) -> *const u8 {
    ffi_guard(ptr::null(), || {
        let Ok(_call) = enter_handle(frame, HandleKind::AndroidVulkanFrame) else {
            return ptr::null();
        };
        unsafe { frame.as_ref() }.map_or(ptr::null(), |frame| frame.pixels.as_ptr())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_android_vulkan_frame_len(
    frame: *const NuxAndroidVulkanFrame,
) -> usize {
    ffi_guard(0, || {
        let Ok(_call) = enter_handle(frame, HandleKind::AndroidVulkanFrame) else {
            return 0;
        };
        unsafe { frame.as_ref() }.map_or(0, |frame| frame.pixels.len())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_android_vulkan_frame_width(
    frame: *const NuxAndroidVulkanFrame,
) -> u32 {
    ffi_guard(0, || {
        let Ok(_call) = enter_handle(frame, HandleKind::AndroidVulkanFrame) else {
            return 0;
        };
        unsafe { frame.as_ref() }.map_or(0, |frame| frame.width)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_android_vulkan_frame_height(
    frame: *const NuxAndroidVulkanFrame,
) -> u32 {
    ffi_guard(0, || {
        let Ok(_call) = enter_handle(frame, HandleKind::AndroidVulkanFrame) else {
            return 0;
        };
        unsafe { frame.as_ref() }.map_or(0, |frame| frame.height)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_android_vulkan_frame_row_stride_bytes(
    frame: *const NuxAndroidVulkanFrame,
) -> u32 {
    ffi_guard(0, || {
        let Ok(_call) = enter_handle(frame, HandleKind::AndroidVulkanFrame) else {
            return 0;
        };
        unsafe { frame.as_ref() }.map_or(0, |frame| frame.row_stride_bytes)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_android_vulkan_frame_pixel_format(
    frame: *const NuxAndroidVulkanFrame,
) -> NuxAndroidVulkanPixelFormat {
    ffi_guard(0, || {
        let Ok(_call) = enter_handle(frame, HandleKind::AndroidVulkanFrame) else {
            return 0;
        };
        if unsafe { frame.as_ref() }.is_some() {
            NUX_ANDROID_VULKAN_PIXEL_FORMAT_RGBA8_PREMULTIPLIED
        } else {
            0
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_android_vulkan_frame_free(
    frame: *mut NuxAndroidVulkanFrame,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if frame.is_null() {
            return NuxStatus::Ok;
        }
        if let Err(status) = remove_handle(frame, HandleKind::AndroidVulkanFrame) {
            return status;
        }
        unsafe { drop(Box::from_raw(frame)) };
        NuxStatus::Ok
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // Serialize live Vulkan instance/device probes within the unit test binary
    // so MoltenVK on macOS does not spuriously fail concurrent initializations.
    static LIVE_VULKAN_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn unsupported_surface_is_distinct_from_driver_and_argument_failures() {
        assert!(surface_attachment(Ok(())).unwrap());
        assert!(
            !surface_attachment(Err(RendererError::Unsupported("presentation extension"))).unwrap()
        );
        assert_eq!(
            surface_attachment(Err(RendererError::Device("device lost".into())))
                .unwrap_err()
                .status,
            NuxStatus::RuntimeError
        );
        assert_eq!(
            surface_attachment(Err(RendererError::InvalidTextureExtent {
                label: "surface",
                width: 0,
                height: 1,
                max_dimension: 4096,
            }))
            .unwrap_err()
            .status,
            NuxStatus::InvalidArgument
        );
    }

    #[test]
    fn surface_admission_and_pending_completion_preserve_exact_revision() {
        let _vk_guard = LIVE_VULKAN_TEST_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        use crate::*;
        unsafe {
            let mut renderer = ptr::null_mut();
            let mut result = ptr::null_mut();
            let status = nux_renderer_new_android_vulkan(2, 2, &mut renderer, &mut result);
            if status != NuxStatus::Ok {
                let mut diagnostic: NuxCapiDiagnosticView = std::mem::zeroed();
                diagnostic.struct_size = std::mem::size_of::<NuxCapiDiagnosticView>() as u32;
                let message = if !result.is_null()
                    && nux_capi_result_diagnostic(result, &mut diagnostic) == NuxStatus::Ok
                {
                    String::from_utf8_lossy(std::slice::from_raw_parts(
                        diagnostic.message.data.cast::<u8>(),
                        diagnostic.message.len,
                    ))
                    .into_owned()
                } else {
                    format!("{status:?}")
                };
                nux_capi_result_free(result);
                assert_ne!(
                    std::env::var("NUXIE_REQUIRE_LIVE_VULKAN_TESTS").as_deref(),
                    Ok("1"),
                    "Vulkan unavailable: {message}"
                );
                return;
            }
            nux_capi_result_free(result);
            let mut file = ptr::null_mut();
            result = ptr::null_mut();
            assert_eq!(
                nux_file_new_empty_android_vulkan(renderer, 4.0, 4.0, &mut file, &mut result),
                NuxStatus::Ok
            );
            nux_capi_result_free(result);
            let mut artboard = ptr::null_mut();
            assert_eq!(
                nux_artboard_instance_new(file, 0, &mut artboard),
                NuxStatus::Ok
            );
            let mut player = ptr::null_mut();
            assert_eq!(nux_player_new_default(artboard, &mut player), NuxStatus::Ok);
            let revision = (&*player).artboard.render_revision.get();
            assert_eq!((&*player).artboard.presented_render_revision.get(), 0);
            let skipped = with_rendered_player(
                renderer,
                player,
                0xff112233,
                NUX_ANDROID_VULKAN_RENDERER_FIT_NONE,
                0.0,
                |_, _| Ok(Some(42)),
                |_, _| panic!("unavailable admission must not render"),
            )
            .unwrap();
            assert_eq!(skipped, 42);
            assert_eq!((&*player).artboard.presented_render_revision.get(), 0);
            let invalid = with_rendered_player::<u32>(
                renderer,
                player,
                0,
                999,
                0.0,
                |_, _| panic!("fit validation must precede admission"),
                |_, _| unreachable!(),
            );
            assert!(invalid.is_err());
            let pixels = with_rendered_player(
                renderer,
                player,
                0xff112233,
                NUX_ANDROID_VULKAN_RENDERER_FIT_NONE,
                0.0,
                |_, _| Ok(None),
                |sink, _| Ok((sink.finish()?, RenderDelivery::Completed)),
            )
            .unwrap();
            assert_eq!(pixels, [0x11, 0x22, 0x33, 0xff].repeat(4));
            assert_eq!(
                (&*player).artboard.presented_render_revision.get(),
                revision
            );
            let mut other_artboard = ptr::null_mut();
            let mut other_player = ptr::null_mut();
            assert_eq!(
                nux_artboard_instance_new(file, 0, &mut other_artboard),
                NuxStatus::Ok
            );
            assert_eq!(
                nux_player_new_default(other_artboard, &mut other_player),
                NuxStatus::Ok
            );
            for mutate_while_pending in [false, true] {
                let occurrence = &(&*player).artboard;
                occurrence.invalidate_render().unwrap();
                let submitted_revision = occurrence.render_revision.get();
                let old_presented = occurrence.presented_render_revision.get();
                let submitted = with_rendered_player(
                    renderer,
                    player,
                    0xff112233,
                    NUX_ANDROID_VULKAN_RENDERER_FIT_NONE,
                    0.0,
                    |_, _| Ok(None),
                    |sink, _| {
                        sink.finish()?;
                        Ok((4, RenderDelivery::Submitted))
                    },
                )
                .unwrap();
                assert_eq!(submitted, 4);
                assert_eq!(occurrence.presented_render_revision.get(), old_presented);
                for _ in 0..3 {
                    let polled = with_rendered_player(
                        renderer,
                        player,
                        0,
                        NUX_ANDROID_VULKAN_RENDERER_FIT_NONE,
                        0.0,
                        |state, player| {
                            state.validate_pending(player)?;
                            Ok(Some(4))
                        },
                        |_, _| panic!("pending polls must not record another frame"),
                    )
                    .unwrap();
                    assert_eq!(polled, 4);
                }
                let wrong = with_rendered_player::<u32>(
                    renderer,
                    other_player,
                    0,
                    NUX_ANDROID_VULKAN_RENDERER_FIT_NONE,
                    0.0,
                    |state, player| {
                        state.complete_pending(player)?;
                        Ok(Some(1))
                    },
                    |_, _| unreachable!(),
                )
                .unwrap_err();
                assert_eq!(wrong.status, NuxStatus::HandleMismatch);
                if mutate_while_pending {
                    occurrence.invalidate_render().unwrap();
                }
                let completed = with_rendered_player(
                    renderer,
                    player,
                    0,
                    NUX_ANDROID_VULKAN_RENDERER_FIT_NONE,
                    0.0,
                    |state, player| {
                        state.complete_pending(player)?;
                        Ok(Some(1))
                    },
                    |_, _| panic!("completing a poll must not record another frame"),
                )
                .unwrap();
                assert_eq!(completed, 1);
                assert_eq!(
                    occurrence.presented_render_revision.get(),
                    if mutate_while_pending {
                        old_presented
                    } else {
                        submitted_revision
                    }
                );
                let duplicate = (&*renderer)
                    .state
                    .borrow()
                    .complete_pending(&*player)
                    .unwrap_err();
                assert_eq!(duplicate.status, NuxStatus::RuntimeError);
            }
            let occurrence = &(&*player).artboard;
            occurrence.invalidate_render().unwrap();
            with_rendered_player(
                renderer,
                player,
                0,
                NUX_ANDROID_VULKAN_RENDERER_FIT_NONE,
                0.0,
                |_, _| Ok(None),
                |sink, _| {
                    sink.finish()?;
                    Ok(((), RenderDelivery::Submitted))
                },
            )
            .unwrap();
            let old_presented = occurrence.presented_render_revision.get();
            assert!((&*renderer).state.borrow().pending.borrow().is_some());
            result = ptr::null_mut();
            assert_eq!(
                nux_renderer_android_vulkan_resize(renderer, 2, 2, &mut result),
                NuxStatus::Ok
            );
            nux_capi_result_free(result);
            assert!((&*renderer).state.borrow().pending.borrow().is_none());
            assert_eq!(occurrence.presented_render_revision.get(), old_presented);
            let mut cpu_frame = ptr::null_mut();
            assert_eq!(
                nux_renderer_android_vulkan_render_player(
                    renderer,
                    player,
                    0,
                    NUX_ANDROID_VULKAN_RENDERER_FIT_NONE,
                    0.0,
                    &mut cpu_frame,
                    ptr::null_mut()
                ),
                NuxStatus::Ok
            );
            assert_eq!(
                occurrence.presented_render_revision.get(),
                occurrence.render_revision.get()
            );
            nux_android_vulkan_frame_free(cpu_frame);
            nux_player_free(other_player);
            nux_artboard_instance_free(other_artboard);
            nux_player_free(player);
            nux_artboard_instance_free(artboard);
            nux_file_free(file);
            nux_renderer_android_vulkan_free(renderer);
        }
    }

    #[test]
    fn layout_fit_refuses_invalid_scales_before_admission() {
        for scale in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let error = with_rendered_player::<()>(
                ptr::null_mut(),
                ptr::null_mut(),
                0,
                NUX_ANDROID_VULKAN_RENDERER_FIT_LAYOUT,
                scale,
                |_, _| panic!("invalid scale reached admission"),
                |_, _| panic!("invalid scale reached completion"),
            )
            .unwrap_err();
            assert_eq!(error.status, NuxStatus::InvalidArgument);
        }
    }

    #[test]
    fn layout_fit_uses_points_to_pixels_and_artboard_origin() {
        use crate::renderer_layout::layout_transform;
        for (bounds, viewport, scale, expected) in [
            (
                (0.0, 0.0, 393.0, 852.0),
                (1179, 2556),
                3.0,
                [3.0, 0.0, 0.0, 3.0, 0.0, 0.0],
            ),
            (
                (0.0, 0.0, 375.0, 667.0),
                (750, 1334),
                2.0,
                [2.0, 0.0, 0.0, 2.0, 0.0, 0.0],
            ),
            (
                (10.0, 20.0, 393.0, 852.0),
                (1179, 2556),
                3.0,
                [3.0, 0.0, 0.0, 3.0, -30.0, -60.0],
            ),
        ] {
            assert_eq!(
                layout_transform(bounds, viewport, scale).unwrap(),
                Mat2D(expected)
            );
        }
        for scale in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(layout_transform((0.0, 0.0, 393.0, 852.0), (1179, 2556), scale).is_err());
        }
        assert!(layout_transform((0.0, 0.0, f32::MAX, f32::MAX), (1, 1), f32::MAX).is_err());
    }

    #[test]
    fn centered_contain_fit_scales_and_letterboxes_authored_bounds() {
        assert_eq!(NUX_ANDROID_VULKAN_RENDERER_FIT_NONE, 0);
        assert_eq!(NUX_ANDROID_VULKAN_RENDERER_FIT_CONTAIN_CENTER, 1);
        assert_eq!(
            centered_contain_transform((0.0, 0.0, 100.0, 50.0), (300, 300))
                .expect("landscape bounds fit"),
            Mat2D([3.0, 0.0, 0.0, 3.0, 0.0, 75.0])
        );
        assert_eq!(
            centered_contain_transform((10.0, -5.0, 100.0, 50.0), (300, 300))
                .expect("offset bounds fit"),
            Mat2D([3.0, 0.0, 0.0, 3.0, -30.0, 90.0])
        );
        assert!(centered_contain_transform((0.0, 0.0, 0.0, 50.0), (300, 300)).is_err());
    }

    #[test]
    fn frame_accessors_expose_owned_tightly_packed_pixels() {
        let frame = Box::into_raw(Box::new(NuxAndroidVulkanFrame {
            pixels: vec![1, 2, 3, 4, 5, 6, 7, 8].into_boxed_slice(),
            width: 2,
            height: 1,
            row_stride_bytes: 8,
        }));
        register_handle(
            frame,
            HandleKind::AndroidVulkanFrame,
            thread::current().id(),
        );
        assert_eq!(unsafe { nux_android_vulkan_frame_len(frame) }, 8);
        assert_eq!(unsafe { nux_android_vulkan_frame_width(frame) }, 2);
        assert_eq!(unsafe { nux_android_vulkan_frame_height(frame) }, 1);
        assert_eq!(
            unsafe { nux_android_vulkan_frame_row_stride_bytes(frame) },
            8
        );
        assert_eq!(
            unsafe { nux_android_vulkan_frame_pixel_format(frame) },
            NUX_ANDROID_VULKAN_PIXEL_FORMAT_RGBA8_PREMULTIPLIED
        );
        let data = unsafe { nux_android_vulkan_frame_data(frame) };
        assert_eq!(
            unsafe { std::slice::from_raw_parts(data, 8) },
            [1, 2, 3, 4, 5, 6, 7, 8]
        );
        assert_eq!(
            unsafe { nux_android_vulkan_frame_free(frame) },
            NuxStatus::Ok
        );
    }

    #[test]
    fn solid_clear_frame_is_rgba8_with_premultiplied_alpha() {
        let _vk_guard = LIVE_VULKAN_TEST_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let Ok(factory) = NativeVulkanFactory::new(2, 2) else {
            assert_ne!(
                std::env::var_os("NUXIE_REQUIRE_LIVE_VULKAN_TESTS").as_deref(),
                Some(std::ffi::OsStr::new("1")),
                "required live Vulkan test resource is unavailable"
            );
            return;
        };
        let frame = factory
            .begin_frame(0x80402010, RenderMode::Msaa)
            .expect("begin solid clear frame");
        let pixels = frame.finish().expect("read solid clear frame");
        assert_eq!(pixels.len(), 2 * 2 * 4);
        assert_eq!(&pixels[..4], &[32, 16, 8, 128]);
    }

    #[test]
    fn pipeline_cache_capi_validates_arguments() {
        use crate::nux_capi_result_free;
        unsafe {
            let mut renderer = ptr::null_mut();
            let mut result = ptr::null_mut();
            assert_eq!(
                nux_renderer_new_android_vulkan_with_cache(
                    2,
                    2,
                    ptr::null(),
                    0,
                    &mut renderer,
                    ptr::null_mut(),
                ),
                NuxStatus::NullArgument
            );
            assert_eq!(
                nux_renderer_new_android_vulkan_with_cache(
                    2,
                    2,
                    ptr::null(),
                    0,
                    ptr::null_mut(),
                    &mut result,
                ),
                NuxStatus::NullArgument
            );
            nux_capi_result_free(result);

            result = ptr::null_mut();
            assert_eq!(
                nux_renderer_new_android_vulkan_with_cache(
                    0,
                    2,
                    ptr::null(),
                    0,
                    &mut renderer,
                    &mut result,
                ),
                NuxStatus::InvalidArgument
            );
            nux_capi_result_free(result);

            result = ptr::null_mut();
            assert_eq!(
                nux_renderer_new_android_vulkan_with_cache(
                    2,
                    2,
                    ptr::null(),
                    16,
                    &mut renderer,
                    &mut result,
                ),
                NuxStatus::NullArgument
            );
            assert!(renderer.is_null());
            nux_capi_result_free(result);

            let dummy = 0u8;
            result = ptr::null_mut();
            assert_eq!(
                nux_renderer_new_android_vulkan_with_cache(
                    2,
                    2,
                    &dummy,
                    (isize::MAX as usize) + 1,
                    &mut renderer,
                    &mut result,
                ),
                NuxStatus::InvalidArgument
            );
            assert!(renderer.is_null());
            nux_capi_result_free(result);

            let mut out_len = 123usize;
            assert_eq!(
                nux_renderer_android_vulkan_pipeline_cache_copy(
                    ptr::null(),
                    ptr::null_mut(),
                    0,
                    &mut out_len,
                    ptr::null_mut(),
                ),
                NuxStatus::NullArgument
            );

            result = ptr::null_mut();
            assert_eq!(
                nux_renderer_android_vulkan_pipeline_cache_copy(
                    ptr::null(),
                    ptr::null_mut(),
                    0,
                    ptr::null_mut(),
                    &mut result,
                ),
                NuxStatus::NullArgument
            );
            nux_capi_result_free(result);

            result = ptr::null_mut();
            out_len = 99;
            assert_eq!(
                nux_renderer_android_vulkan_pipeline_cache_copy(
                    ptr::null(),
                    ptr::null_mut(),
                    8,
                    &mut out_len,
                    &mut result,
                ),
                NuxStatus::NullArgument
            );
            assert_eq!(out_len, 0);
            nux_capi_result_free(result);

            let mut buf = [0u8; 4];
            result = ptr::null_mut();
            out_len = 99;
            assert_eq!(
                nux_renderer_android_vulkan_pipeline_cache_copy(
                    ptr::null(),
                    buf.as_mut_ptr(),
                    (isize::MAX as usize) + 1,
                    &mut out_len,
                    &mut result,
                ),
                NuxStatus::InvalidArgument
            );
            assert_eq!(out_len, 0);
            nux_capi_result_free(result);

            result = ptr::null_mut();
            out_len = 99;
            assert_eq!(
                nux_renderer_android_vulkan_pipeline_cache_copy(
                    ptr::null(),
                    ptr::null_mut(),
                    0,
                    &mut out_len,
                    &mut result,
                ),
                NuxStatus::NullArgument
            );
            assert_eq!(out_len, 0);
            nux_capi_result_free(result);
        }
    }

    #[test]
    fn pipeline_cache_capi_round_trip_and_two_pass_copy() {
        let _vk_guard = LIVE_VULKAN_TEST_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        use crate::*;
        unsafe {
            // Probe live Vulkan availability independently with the baseline
            // unseeded constructor so cache-constructor regressions never mask
            // themselves as an unavailable Vulkan environment.
            let mut probe = ptr::null_mut();
            let mut probe_result = ptr::null_mut();
            let probe_status = nux_renderer_new_android_vulkan(2, 2, &mut probe, &mut probe_result);
            nux_capi_result_free(probe_result);
            if probe_status != NuxStatus::Ok {
                assert_ne!(
                    std::env::var_os("NUXIE_REQUIRE_LIVE_VULKAN_TESTS").as_deref(),
                    Some(std::ffi::OsStr::new("1")),
                    "required live Vulkan test resource is unavailable"
                );
                return;
            }
            assert_eq!(nux_renderer_android_vulkan_free(probe), NuxStatus::Ok);

            // Incompatible cache headers must be discarded without failing.
            let foreign_header = b"not-a-valid-vk-pipeline-cache-blob";
            let mut renderer = ptr::null_mut();
            let mut result = ptr::null_mut();
            assert_eq!(
                nux_renderer_new_android_vulkan_with_cache(
                    2,
                    2,
                    foreign_header.as_ptr(),
                    foreign_header.len(),
                    &mut renderer,
                    &mut result,
                ),
                NuxStatus::Ok
            );
            nux_capi_result_free(result);
            assert!(
                !(&*renderer)
                    .state
                    .borrow()
                    .factory
                    .borrow()
                    .native
                    .borrow()
                    .pipeline_cache_seeded()
            );

            // Render a frame so the Vulkan pipeline cache populates.
            let mut file = ptr::null_mut();
            result = ptr::null_mut();
            assert_eq!(
                nux_file_new_empty_android_vulkan(renderer, 2.0, 2.0, &mut file, &mut result),
                NuxStatus::Ok
            );
            nux_capi_result_free(result);
            let mut artboard = ptr::null_mut();
            assert_eq!(
                nux_artboard_instance_new(file, 0, &mut artboard),
                NuxStatus::Ok
            );
            let mut player = ptr::null_mut();
            assert_eq!(nux_player_new_default(artboard, &mut player), NuxStatus::Ok);
            let mut cpu_frame = ptr::null_mut();
            assert_eq!(
                nux_renderer_android_vulkan_render_player(
                    renderer,
                    player,
                    0xff112233,
                    NUX_ANDROID_VULKAN_RENDERER_FIT_NONE,
                    0.0,
                    &mut cpu_frame,
                    ptr::null_mut(),
                ),
                NuxStatus::Ok
            );
            nux_android_vulkan_frame_free(cpu_frame);
            nux_player_free(player);
            nux_artboard_instance_free(artboard);
            nux_file_free(file);

            // Pass 1: query required length with out_buf == NULL, capacity == 0.
            let mut required_len = usize::MAX;
            result = ptr::null_mut();
            assert_eq!(
                nux_renderer_android_vulkan_pipeline_cache_copy(
                    renderer,
                    ptr::null_mut(),
                    0,
                    &mut required_len,
                    &mut result,
                ),
                NuxStatus::Ok
            );
            nux_capi_result_free(result);

            let native_size = (&*renderer)
                .state
                .borrow()
                .factory
                .borrow()
                .native
                .borrow()
                .pipeline_cache_data_size();
            assert_eq!(required_len, native_size);

            if required_len > 0 {
                // Insufficient capacity returns LimitExceeded without touching buffer.
                let mut short_buf = vec![0xAAu8; required_len - 1];
                let mut needed = 0usize;
                result = ptr::null_mut();
                assert_eq!(
                    nux_renderer_android_vulkan_pipeline_cache_copy(
                        renderer,
                        short_buf.as_mut_ptr(),
                        short_buf.len(),
                        &mut needed,
                        &mut result,
                    ),
                    NuxStatus::LimitExceeded
                );
                nux_capi_result_free(result);
                assert!(needed >= required_len);
                assert!(short_buf.iter().all(|&b| b == 0xAA));

                // Pass 2: copy into sized buffer.
                let mut cache_buf = vec![0u8; needed];
                let mut copied_len = 0usize;
                result = ptr::null_mut();
                assert_eq!(
                    nux_renderer_android_vulkan_pipeline_cache_copy(
                        renderer,
                        cache_buf.as_mut_ptr(),
                        cache_buf.len(),
                        &mut copied_len,
                        &mut result,
                    ),
                    NuxStatus::Ok
                );
                nux_capi_result_free(result);
                assert!(copied_len > 0 && copied_len <= cache_buf.len());

                // Seed a new renderer with the exported cache bytes.
                let mut seeded = ptr::null_mut();
                result = ptr::null_mut();
                assert_eq!(
                    nux_renderer_new_android_vulkan_with_cache(
                        2,
                        2,
                        cache_buf.as_ptr(),
                        copied_len,
                        &mut seeded,
                        &mut result,
                    ),
                    NuxStatus::Ok
                );
                nux_capi_result_free(result);
                assert!(
                    (&*seeded)
                        .state
                        .borrow()
                        .factory
                        .borrow()
                        .native
                        .borrow()
                        .pipeline_cache_seeded()
                );
                assert_eq!(nux_renderer_android_vulkan_free(seeded), NuxStatus::Ok);

                // A persisted blob with matching device/UUID but an invalid
                // declared v1 header size (> 32, even > cache_len) must be
                // discarded rather than passed to vkCreatePipelineCache.
                let mut oversized_header = cache_buf[..copied_len].to_vec();
                let bogus_header_size = (copied_len as u32).saturating_add(64);
                oversized_header[0..4].copy_from_slice(&bogus_header_size.to_ne_bytes());
                let mut rejected = ptr::null_mut();
                result = ptr::null_mut();
                assert_eq!(
                    nux_renderer_new_android_vulkan_with_cache(
                        2,
                        2,
                        oversized_header.as_ptr(),
                        oversized_header.len(),
                        &mut rejected,
                        &mut result,
                    ),
                    NuxStatus::Ok
                );
                nux_capi_result_free(result);
                assert!(
                    !(&*rejected)
                        .state
                        .borrow()
                        .factory
                        .borrow()
                        .native
                        .borrow()
                        .pipeline_cache_seeded()
                );
                assert_eq!(nux_renderer_android_vulkan_free(rejected), NuxStatus::Ok);
            }

            assert_eq!(nux_renderer_android_vulkan_free(renderer), NuxStatus::Ok);
        }
    }

    #[cfg(feature = "scripting")]
    fn compile_dpr_canvas_luau() -> Vec<u8> {
        const SRC: &str = r#"
return function(factory_ctx)
    local ctx = factory_ctx
    return {
        init = function(self, context)
            ctx = context
            context:emit("dpr_init", context:pixelRatio())
            return true
        end,
        resize = function(self, _size)
            if ctx ~= nil then
                ctx:emit("dpr_resize", ctx:pixelRatio())
            end
        end,
        draw = function(self, _renderer) end,
    }
end
"#;
        nux_luau_common::set_all_flags(true);
        let bytecode = nux_luau_compiler::compile_source(SRC, &Default::default())
            .expect("compile canvas luau");
        let mut enveloped = Vec::with_capacity(1 + bytecode.len());
        enveloped.push(0u8);
        enveloped.extend_from_slice(&bytecode);
        enveloped
    }

    #[cfg(feature = "scripting")]
    fn build_canvas_input_scroll_batch(script_name: &str) -> Vec<u8> {
        use nux::engine::{
            NxcbBuilder, ObjectRef,
            input::TYPE_TEXT_INPUT,
            scene::TYPE_LAYOUT_COMPONENT,
            scene3d::{PROP_SCENE3D_EVENT_PAYLOAD_KIND, TYPE_SCENE3D_EVENT_SLOT},
            script::{
                PROP_COMPONENT_NAME, PROP_SCRIPTED_DRAWABLE_ASSET_ID, TYPE_SCRIPTED_DRAWABLE,
            },
            scroll::{PROP_DRAG_DIRECTION, TYPE_SCROLL_CONSTRAINT},
            semantics::{PROP_SEMANTIC_LABEL, PROP_SEMANTIC_ROLE, TYPE_SEMANTIC_DATA},
        };
        const LAYOUT_CSS_STYLE: u16 = 61000;
        const DISPLAY: u16 = 61000;
        const OVERFLOW_Y: u16 = 61004;
        const FLEX_DIRECTION: u16 = 61006;
        const FLEX_SHRINK: u16 = 61009;
        const WIDTH_KIND: u16 = 61021;
        const HEIGHT_KIND: u16 = 61024;
        const ROOT: ObjectRef = ObjectRef::Loaded(0);

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
            .create(2, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), FLEX_DIRECTION, 2)
            .set_unsigned(ObjectRef::Id(2), WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), WIDTH_KIND + 1, 64.0)
            .set_unsigned(ObjectRef::Id(2), HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), HEIGHT_KIND + 1, 64.0)
            .set_unsigned(ObjectRef::Id(2), OVERFLOW_Y, 3)
            .create(3, TYPE_SCROLL_CONSTRAINT, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(3), PROP_DRAG_DIRECTION, 1)
            .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(11, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(11), DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(11), WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), WIDTH_KIND + 1, 64.0)
            .set_unsigned(ObjectRef::Id(11), HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), HEIGHT_KIND + 1, 32.0)
            .set_number(ObjectRef::Id(11), FLEX_SHRINK, 0.0)
            .create(12, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(10)), None)
            .set_asset(
                ObjectRef::Id(12),
                PROP_SCRIPTED_DRAWABLE_ASSET_ID,
                script_name,
            )
            .create(13, TYPE_SCENE3D_EVENT_SLOT, Some(ObjectRef::Id(12)), None)
            .set_text(ObjectRef::Id(13), PROP_COMPONENT_NAME, "dpr_init")
            .set_unsigned(ObjectRef::Id(13), PROP_SCENE3D_EVENT_PAYLOAD_KIND, 1)
            .create(14, TYPE_SCENE3D_EVENT_SLOT, Some(ObjectRef::Id(12)), None)
            .set_text(ObjectRef::Id(14), PROP_COMPONENT_NAME, "dpr_resize")
            .set_unsigned(ObjectRef::Id(14), PROP_SCENE3D_EVENT_PAYLOAD_KIND, 1)
            .create(
                20,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(10)),
            )
            .create(21, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(20)), None)
            .set_unsigned(ObjectRef::Id(21), DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(21), WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), WIDTH_KIND + 1, 64.0)
            .set_unsigned(ObjectRef::Id(21), HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), HEIGHT_KIND + 1, 32.0)
            .set_number(ObjectRef::Id(21), FLEX_SHRINK, 0.0)
            .create(22, TYPE_TEXT_INPUT, Some(ObjectRef::Id(20)), None)
            .create(23, TYPE_SEMANTIC_DATA, Some(ObjectRef::Id(20)), None)
            .set_unsigned(ObjectRef::Id(23), PROP_SEMANTIC_ROLE, 11)
            .set_text(ObjectRef::Id(23), PROP_SEMANTIC_LABEL, "question")
            .create(
                30,
                TYPE_LAYOUT_COMPONENT,
                Some(ObjectRef::Id(1)),
                Some(ObjectRef::Id(20)),
            )
            .create(31, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(30)), None)
            .set_unsigned(ObjectRef::Id(31), DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(31), WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(31), WIDTH_KIND + 1, 64.0)
            .set_unsigned(ObjectRef::Id(31), HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(31), HEIGHT_KIND + 1, 128.0)
            .set_number(ObjectRef::Id(31), FLEX_SHRINK, 0.0);
        b.finish()
    }

    #[cfg(feature = "scripting")]
    unsafe fn step_with_number_events(
        player: *mut NuxPlayer,
    ) -> (crate::NuxPlayerSchedulingInfo, Vec<(String, f32)>) {
        use crate::*;
        let mut step_result = ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_step(player, &NuxPlayerStep::default(), &raw mut step_result) },
            NuxStatus::Ok
        );
        let mut sched = NuxPlayerSchedulingInfo::default();
        assert_eq!(
            unsafe { nux_player_step_result_scheduling(step_result, &raw mut sched) },
            NuxStatus::Ok
        );
        let mut info = NuxPlayerStepInfo::default();
        assert_eq!(
            unsafe { nux_player_step_result_info(step_result, &raw mut info) },
            NuxStatus::Ok
        );
        let mut events = Vec::new();
        for i in 0..info.event_count {
            let mut ev = NuxPlayerEventView::default();
            assert_eq!(
                unsafe { nux_player_step_result_event(step_result, i, &raw mut ev) },
                NuxStatus::Ok
            );
            let name = if ev.name.data.is_null() || ev.name.len == 0 {
                String::new()
            } else {
                let bytes =
                    unsafe { std::slice::from_raw_parts(ev.name.data.cast::<u8>(), ev.name.len) };
                String::from_utf8(bytes.to_vec()).expect("utf8 event name")
            };
            if ev.property_count > 0 {
                let mut prop = NuxPlayerEventPropertyView::default();
                assert_eq!(
                    unsafe {
                        nux_player_step_result_event_property(step_result, i, 0, &raw mut prop)
                    },
                    NuxStatus::Ok
                );
                if prop.kind == NUX_PLAYER_EVENT_PROPERTY_KIND_NUMBER {
                    events.push((name, prop.number_value));
                }
            }
        }
        assert_eq!(
            unsafe { nux_player_step_result_free(step_result) },
            NuxStatus::Ok
        );
        (sched, events)
    }

    #[cfg(feature = "scripting")]
    unsafe fn mount_batch_and_step(
        player: *mut NuxPlayer,
        bytes: Vec<u8>,
    ) -> (crate::NuxPlayerSchedulingInfo, Vec<(String, f32)>) {
        use crate::*;
        struct ApplyOnce {
            bytes: Vec<u8>,
            applied: bool,
        }
        unsafe extern "C" fn drive(
            context: *mut c_void,
            round: *const NuxPlayerDriverRound,
            writer: *mut NuxSceneWriter,
        ) -> NuxStatus {
            let state = unsafe { &mut *context.cast::<ApplyOnce>() };
            if unsafe { (*round).index } != 0 || state.applied {
                return NuxStatus::Ok;
            }
            state.applied = true;
            let mut root: NuxSceneObject = unsafe { std::mem::zeroed() };
            root.struct_size = std::mem::size_of::<NuxSceneObject>() as u32;
            root.object_kind = NUX_SCENE_COMMAND_OBJECT_LOADED;
            let mut outcome: NuxSceneCommandOutcome = unsafe { std::mem::zeroed() };
            outcome.struct_size = std::mem::size_of::<NuxSceneCommandOutcome>() as u32;
            let status = unsafe {
                nux_scene_writer_apply_commands(
                    writer,
                    &root,
                    state.bytes.as_ptr(),
                    state.bytes.len(),
                    &mut outcome,
                )
            };
            assert_eq!(status, NuxStatus::Ok);
            assert_eq!(outcome.refusal, NUX_SCENE_COMMAND_REFUSAL_NONE);
            NuxStatus::Ok
        }
        let mut state = ApplyOnce {
            bytes,
            applied: false,
        };
        let driver = NuxPlayerDriver {
            struct_size: std::mem::size_of::<NuxPlayerDriver>() as u32,
            context: ptr::from_mut(&mut state).cast(),
            drive: Some(drive),
            release: None,
        };
        unsafe {
            assert_eq!(nux_player_driver_set(player, &driver), NuxStatus::Ok);
            let out = step_with_number_events(player);
            assert_eq!(nux_player_driver_clear(player), NuxStatus::Ok);
            assert!(state.applied);
            out
        }
    }

    #[cfg(feature = "scripting")]
    unsafe fn assert_semantics_and_scroll_ok(player: *mut NuxPlayer) {
        use crate::*;
        unsafe {
            let mut snap = ptr::null_mut();
            assert_eq!(
                nux_player_semantic_snapshot(player, &raw mut snap),
                NuxStatus::Ok
            );
            assert_eq!(
                nux_player_validate_semantic_snapshot(player, snap),
                NuxStatus::Ok
            );
            let mut info = NuxSemanticSnapshotInfo {
                struct_size: std::mem::size_of::<NuxSemanticSnapshotInfo>() as u32,
                ..NuxSemanticSnapshotInfo::default()
            };
            assert_eq!(
                nux_semantic_snapshot_info(snap, &raw mut info),
                NuxStatus::Ok
            );
            assert!(info.node_count >= 1);
            assert!(info.scroll_region_count >= 1);
            let mut region = NuxScrollRegionView {
                struct_size: std::mem::size_of::<NuxScrollRegionView>() as u32,
                ..NuxScrollRegionView::default()
            };
            assert_eq!(
                nux_semantic_snapshot_scroll_region(snap, 0, &raw mut region),
                NuxStatus::Ok
            );
            assert!(region.range_y > 0.0);
            assert_eq!(nux_semantic_snapshot_free(snap), NuxStatus::Ok);
        }
    }

    #[cfg(feature = "scripting")]
    #[test]
    fn pending_presentation_completion_preserves_semantic_snapshot_across_dpr_changes() {
        use crate::*;
        let script_bytes = compile_dpr_canvas_luau();
        unsafe {
            let mut file = ptr::null_mut();
            assert_eq!(
                nux_file_new_empty(64.0, 64.0, &NuxRenderCallbacks::default(), &mut file),
                NuxStatus::Ok
            );
            let script_name = "sound.luau";
            assert_eq!(
                nux_file_register_script(
                    file,
                    NuxStringView {
                        data: script_name.as_ptr().cast(),
                        len: script_name.len(),
                    },
                    script_bytes.as_ptr(),
                    script_bytes.len(),
                ),
                NuxStatus::Ok
            );
            let mut artboard = ptr::null_mut();
            assert_eq!(
                nux_artboard_instance_new(file, 0, &mut artboard),
                NuxStatus::Ok
            );
            let mut player = ptr::null_mut();
            assert_eq!(nux_player_new_default(artboard, &mut player), NuxStatus::Ok);
            assert_eq!(nux_player_enable_semantics(player), NuxStatus::Ok);
            assert_eq!(
                nux_player_layout_size_set(player, 64.0, 64.0),
                NuxStatus::Ok
            );

            let (sched0, events0) =
                mount_batch_and_step(player, build_canvas_input_scroll_batch(script_name));
            assert!(
                events0
                    .iter()
                    .any(|(name, v)| name == "dpr_init" && (*v - 1.0).abs() < 1e-3),
                "expected initial mount at default DPR 1.0, got {events0:?}"
            );

            // Simulate Android Vulkan Frame-0 render at 3.0x DPR followed by deferred
            // PendingPresentation completion: pixel_ratio updates to 3.0 (marking canvas
            // pixel_ratio_dirty), yet completion must preserve render_revision == presented_revision.
            let occurrence = Rc::clone(&(&*player).artboard);
            {
                let mut engine = occurrence.engine.as_ref().expect("engine").borrow_mut();
                assert!(engine.player.set_pixel_ratio(3.0));
                assert!(engine.player.has_pending_pixel_ratio_resize());
            }
            PendingPresentation {
                occurrence: Rc::clone(&occurrence),
                revision: sched0.render_revision,
            }
            .complete()
            .expect("pending completion succeeds");
            assert_eq!(
                occurrence.presented_render_revision.get(),
                occurrence.render_revision.get()
            );
            assert_semantics_and_scroll_ok(player);

            // Follow-up step dispatches dpr_resize=3.0 and advances render_revision cleanly.
            let (sched1, events1) = step_with_number_events(player);
            assert!(sched1.render_required);
            assert!(sched1.render_revision > sched0.render_revision);
            assert!(
                events1
                    .iter()
                    .any(|(name, v)| name == "dpr_resize" && (*v - 3.0).abs() < 1e-3),
                "expected dpr_resize=3.0 on follow-up step, got {events1:?}"
            );
            PendingPresentation {
                occurrence: Rc::clone(&occurrence),
                revision: sched1.render_revision,
            }
            .complete()
            .expect("post-resize completion succeeds");
            assert_semantics_and_scroll_ok(player);

            // Mid-session 3.0 -> 2.0 DPR switch via render-time set_pixel_ratio + PendingPresentation.
            {
                let mut engine = occurrence.engine.as_ref().expect("engine").borrow_mut();
                assert!(engine.player.set_pixel_ratio(2.0));
                assert!(engine.player.has_pending_pixel_ratio_resize());
            }
            PendingPresentation {
                occurrence: Rc::clone(&occurrence),
                revision: sched1.render_revision,
            }
            .complete()
            .expect("mid-session DPR switch completion succeeds");
            assert_eq!(
                occurrence.presented_render_revision.get(),
                occurrence.render_revision.get()
            );
            assert_semantics_and_scroll_ok(player);

            let (sched2, events2) = step_with_number_events(player);
            assert!(sched2.render_required);
            assert!(
                events2
                    .iter()
                    .any(|(name, v)| name == "dpr_resize" && (*v - 2.0).abs() < 1e-3),
                "expected dpr_resize=2.0 after mid-session switch, got {events2:?}"
            );
            PendingPresentation {
                occurrence: Rc::clone(&occurrence),
                revision: sched2.render_revision,
            }
            .complete()
            .expect("post-switch completion succeeds");
            assert_semantics_and_scroll_ok(player);

            // Mid-session 2.0 -> 1.0 switch via nux_player_pixel_ratio_set + step(0).
            assert_eq!(nux_player_pixel_ratio_set(player, 1.0), NuxStatus::Ok);
            let (sched3, events3) = step_with_number_events(player);
            assert!(sched3.render_required);
            assert!(
                events3
                    .iter()
                    .any(|(name, v)| name == "dpr_resize" && (*v - 1.0).abs() < 1e-3),
                "expected dpr_resize=1.0 after nux_player_pixel_ratio_set(1.0), got {events3:?}"
            );
            PendingPresentation {
                occurrence: Rc::clone(&occurrence),
                revision: sched3.render_revision,
            }
            .complete()
            .expect("1.0x completion succeeds");
            assert_semantics_and_scroll_ok(player);

            assert_eq!(nux_player_free(player), NuxStatus::Ok);
            assert_eq!(nux_artboard_instance_free(artboard), NuxStatus::Ok);
            assert_eq!(nux_file_free(file), NuxStatus::Ok);
        }
    }

    #[cfg(feature = "scripting")]
    #[test]
    fn high_dpi_vulkan_render_and_pending_completion_preserve_semantic_snapshot() {
        use crate::*;
        let _vk_guard = LIVE_VULKAN_TEST_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let script_bytes = compile_dpr_canvas_luau();
        unsafe {
            let mut renderer = ptr::null_mut();
            let mut result = ptr::null_mut();
            let status = nux_renderer_new_android_vulkan(192, 192, &mut renderer, &mut result);
            if status != NuxStatus::Ok {
                let mut diagnostic: NuxCapiDiagnosticView = std::mem::zeroed();
                diagnostic.struct_size = std::mem::size_of::<NuxCapiDiagnosticView>() as u32;
                let message = if !result.is_null()
                    && nux_capi_result_diagnostic(result, &mut diagnostic) == NuxStatus::Ok
                {
                    String::from_utf8_lossy(std::slice::from_raw_parts(
                        diagnostic.message.data.cast::<u8>(),
                        diagnostic.message.len,
                    ))
                    .into_owned()
                } else {
                    format!("{status:?}")
                };
                nux_capi_result_free(result);
                assert_ne!(
                    std::env::var("NUXIE_REQUIRE_LIVE_VULKAN_TESTS").as_deref(),
                    Ok("1"),
                    "Vulkan unavailable: {message}"
                );
                return;
            }
            nux_capi_result_free(result);

            let mut file = ptr::null_mut();
            result = ptr::null_mut();
            assert_eq!(
                nux_file_new_empty_android_vulkan(renderer, 64.0, 64.0, &mut file, &mut result),
                NuxStatus::Ok
            );
            nux_capi_result_free(result);
            let script_name = "sound.luau";
            assert_eq!(
                nux_file_register_script(
                    file,
                    NuxStringView {
                        data: script_name.as_ptr().cast(),
                        len: script_name.len(),
                    },
                    script_bytes.as_ptr(),
                    script_bytes.len(),
                ),
                NuxStatus::Ok
            );

            let mut artboard = ptr::null_mut();
            assert_eq!(
                nux_artboard_instance_new(file, 0, &mut artboard),
                NuxStatus::Ok
            );
            let mut player = ptr::null_mut();
            assert_eq!(nux_player_new_default(artboard, &mut player), NuxStatus::Ok);
            assert_eq!(nux_player_enable_semantics(player), NuxStatus::Ok);
            assert_eq!(
                nux_player_layout_size_set(player, 64.0, 64.0),
                NuxStatus::Ok
            );
            let _ = mount_batch_and_step(player, build_canvas_input_scroll_batch(script_name));

            // Frame 0: synchronous RenderDelivery::Completed at 3.0x DPR.
            let _ = with_rendered_player(
                renderer,
                player,
                0xff00_0000,
                NUX_ANDROID_VULKAN_RENDERER_FIT_LAYOUT,
                3.0,
                |_, _| Ok(None),
                |sink, _| Ok((sink.finish()?, RenderDelivery::Completed)),
            )
            .expect("3x render completes");
            assert_semantics_and_scroll_ok(player);

            // Mid-session 3.0 -> 2.0 switch via deferred RenderDelivery::Submitted + complete_pending.
            result = ptr::null_mut();
            assert_eq!(
                nux_renderer_android_vulkan_resize(renderer, 128, 128, &mut result),
                NuxStatus::Ok
            );
            nux_capi_result_free(result);
            with_rendered_player(
                renderer,
                player,
                0xff00_0000,
                NUX_ANDROID_VULKAN_RENDERER_FIT_LAYOUT,
                2.0,
                |_, _| Ok(None),
                |sink, _| {
                    sink.finish()?;
                    Ok(((), RenderDelivery::Submitted))
                },
            )
            .expect("2x submitted");
            with_rendered_player(
                renderer,
                player,
                0,
                NUX_ANDROID_VULKAN_RENDERER_FIT_LAYOUT,
                2.0,
                |state, player| {
                    state.complete_pending(player)?;
                    Ok(Some(()))
                },
                |_, _| panic!("completing pending frame must not re-record"),
            )
            .expect("2x pending completed");
            assert_semantics_and_scroll_ok(player);

            assert_eq!(nux_player_free(player), NuxStatus::Ok);
            assert_eq!(nux_artboard_instance_free(artboard), NuxStatus::Ok);
            assert_eq!(nux_file_free(file), NuxStatus::Ok);
            assert_eq!(nux_renderer_android_vulkan_free(renderer), NuxStatus::Ok);
        }
    }

    #[test]
    fn sequential_files_drain_pending_destroys_and_image_cache_on_android_vulkan_teardown() {
        let _guard = LIVE_VULKAN_TEST_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        use crate::*;
        unsafe {
            let mut renderer = ptr::null_mut();
            let mut result = ptr::null_mut();
            let status = nux_renderer_new_android_vulkan(16, 16, &mut renderer, &mut result);
            if status != NuxStatus::Ok {
                if !result.is_null() {
                    nux_capi_result_free(result);
                }
                return;
            }
            nux_capi_result_free(result);

            let png_bytes = include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../fixtures/renderer/image_paint/batdude.png"
            ));
            for cycle in 0..2 {
                let mut file = ptr::null_mut();
                result = ptr::null_mut();
                assert_eq!(
                    nux_file_new_empty_android_vulkan(
                        renderer,
                        16.0,
                        16.0,
                        &mut file,
                        &mut result,
                    ),
                    NuxStatus::Ok
                );
                nux_capi_result_free(result);

                let name = NuxStringView {
                    data: b"hero".as_ptr().cast(),
                    len: 4,
                };
                assert_eq!(
                    nux_file_register_image(
                        file,
                        name,
                        png_bytes.as_ptr(),
                        png_bytes.len(),
                        0.0,
                        0.0,
                    ),
                    NuxStatus::Ok
                );
                let bad_name = NuxStringView {
                    data: b"bad".as_ptr().cast(),
                    len: 3,
                };
                let invalid = vec![0xABu8; 32 * 1024];
                let stream_before_invalid = (&*renderer)
                    .state
                    .borrow()
                    .factory
                    .borrow()
                    .session
                    .stream_bytes();
                for _ in 0..3 {
                    assert_eq!(
                        nux_file_register_image(
                            file,
                            bad_name,
                            invalid.as_ptr(),
                            invalid.len(),
                            0.0,
                            0.0,
                        ),
                        NuxStatus::ImportError
                    );
                }
                assert_eq!(
                    (&*renderer)
                        .state
                        .borrow()
                        .factory
                        .borrow()
                        .session
                        .stream_bytes(),
                    stream_before_invalid,
                    "failed image imports must not append bytes to the deferred stream"
                );

                let mut artboard = ptr::null_mut();
                assert_eq!(
                    nux_artboard_instance_new(file, 0, &mut artboard),
                    NuxStatus::Ok
                );
                let mut player = ptr::null_mut();
                assert_eq!(nux_player_new_default(artboard, &mut player), NuxStatus::Ok);

                let mut frame = ptr::null_mut();
                assert_eq!(
                    nux_renderer_android_vulkan_render_player(
                        renderer,
                        player,
                        0xff00_0000,
                        NUX_ANDROID_VULKAN_RENDERER_FIT_NONE,
                        0.0,
                        &mut frame,
                        ptr::null_mut(),
                    ),
                    NuxStatus::Ok
                );
                assert_eq!(nux_android_vulkan_frame_free(frame), NuxStatus::Ok);

                let live_before = (&*renderer)
                    .state
                    .borrow()
                    .factory
                    .borrow()
                    .replayer
                    .borrow()
                    .gpu_census();
                assert_eq!(live_before.images, 1);

                assert_eq!(nux_player_free(player), NuxStatus::Ok);
                assert_eq!(nux_artboard_instance_free(artboard), NuxStatus::Ok);
                assert_eq!(nux_file_free(file), NuxStatus::Ok);

                let (live_after, cache_len, pending_empty, purgatory_len) = {
                    let state = (&*renderer).state.borrow();
                    let factory = state.factory.borrow();
                    let census = factory.replayer.borrow().gpu_census();
                    let cache_len = factory.session.live_image_cache_len();
                    let mut session = factory.session.clone();
                    let empty = session.take_pending_destroys().empty();
                    let purgatory = factory.native.borrow().purgatory_len();
                    (census, cache_len, empty, purgatory)
                };
                assert_eq!(
                    live_after.live_objects(),
                    0,
                    "cycle {cycle}: Android Vulkan teardown must drain resident objects immediately"
                );
                assert_eq!(
                    cache_len, 0,
                    "cycle {cycle}: Android Vulkan teardown must prune dead image cache entries"
                );
                assert!(
                    pending_empty,
                    "cycle {cycle}: Android Vulkan teardown must leave 0 pending destroys"
                );
                assert_eq!(
                    purgatory_len, 0,
                    "cycle {cycle}: Android Vulkan teardown must reclaim retired allocations from GPUResourceManager purgatory"
                );
            }

            // Closing an unrendered file with a registered image must discard
            // the abandoned DecodeImage blob and drain pending destroys.
            let abandoned_name = crate::NuxStringView {
                data: b"abandoned.png".as_ptr().cast(),
                len: 13,
            };
            for cycle in 0..2 {
                let mut file = ptr::null_mut();
                let mut file_result = ptr::null_mut();
                assert_eq!(
                    nux_file_new_empty_android_vulkan(
                        renderer,
                        16.0,
                        16.0,
                        &raw mut file,
                        &raw mut file_result,
                    ),
                    NuxStatus::Ok
                );
                assert_eq!(nux_capi_result_free(file_result), NuxStatus::Ok);
                assert_eq!(
                    nux_file_register_image(
                        file,
                        abandoned_name,
                        png_bytes.as_ptr(),
                        png_bytes.len(),
                        0.0,
                        0.0,
                    ),
                    NuxStatus::Ok
                );
                assert_eq!(nux_file_free(file), NuxStatus::Ok);
                let (stream_after, cache_len, pending_empty) = {
                    let state = (&*renderer).state.borrow();
                    let factory = state.factory.borrow();
                    let stream_after = factory.session.stream_bytes();
                    let cache_len = factory.session.live_image_cache_len();
                    let mut session = factory.session.clone();
                    let empty = session.take_pending_destroys().empty();
                    (stream_after, cache_len, empty)
                };
                assert_eq!(
                    stream_after, 0,
                    "abandoned cycle {cycle}: Android Vulkan teardown must discard abandoned image blobs"
                );
                assert_eq!(
                    cache_len, 0,
                    "abandoned cycle {cycle}: Android Vulkan teardown must prune dead image cache entries"
                );
                assert!(
                    pending_empty,
                    "abandoned cycle {cycle}: Android Vulkan teardown must leave 0 pending destroys"
                );
            }

            assert_eq!(nux_renderer_android_vulkan_free(renderer), NuxStatus::Ok);
        }
    }
}

/// Run `present` for one video of a player imported through this renderer's
/// exact Vulkan domain; any other renderer domain fails.
fn with_android_vulkan_video(
    renderer: *const NuxAndroidVulkanRenderer,
    player: *const NuxPlayer,
    component_id: usize,
    present: impl FnOnce(
        &mut AndroidVulkanRendererState,
        super::video::VideoTarget<'_>,
        &super::ArtboardOccurrence,
    ) -> Result<(), NuxStatus>,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        super::video::status((|| {
            let _renderer = enter_handle(renderer, HandleKind::AndroidVulkanRenderer)?;
            let renderer = unsafe { &*renderer };
            super::video::with_video_target(player, component_id, |video, occurrence| {
                match &occurrence.renderer_domain {
                    RendererDomainBinding::AndroidVulkan {
                        domain, generation, ..
                    } if Arc::ptr_eq(domain, &renderer.domain)
                            && *generation
                                == renderer.domain.generation.load(Ordering::Relaxed) => {}
                    _ => return Err(NuxStatus::HandleMismatch),
                }
                let mut state = renderer
                    .state
                    .try_borrow_mut()
                    .map_err(|_| NuxStatus::ReentrantCall)?;
                present(&mut state, video, occurrence)
            })
        })())
    })
}

/// Upload a video frame through the exact renderer domain used to import the
/// player. Old decoder generations are ignored; wrong renderer domains fail.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_video_present_android_vulkan(
    renderer: *const NuxAndroidVulkanRenderer,
    player: *const NuxPlayer,
    component_id: usize,
    frame: *const super::NuxVideoFrame,
) -> NuxStatus {
    with_android_vulkan_video(
        renderer,
        player,
        component_id,
        |state, video, occurrence| unsafe {
            super::video::present_frame_target(video, occurrence, frame, |w, h, row, pixels| {
                state
                    .factory
                    .borrow_mut()
                    .upload_rgba8_premul_srgb(w, h, row, pixels)
                    .map_err(|_| NuxStatus::RuntimeError)
            })
        },
    )
}

/// Present a video frame without copying its pixels through the CPU: the
/// renderer imports the hardware buffer and converts it from YUV to RGBA on
/// the GPU with the buffer's own matrix and range, into textures it reuses
/// for this video. Generation and renderer-domain rules match
/// `nux_player_video_present_android_vulkan`; the same 64 MiB frame limit
/// applies to the displayed width * height * 4. Returns `RuntimeError` when
/// the Vulkan device cannot import hardware buffers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_video_present_android_hardware_buffer(
    renderer: *const NuxAndroidVulkanRenderer,
    player: *const NuxPlayer,
    component_id: usize,
    frame: *const super::NuxVideoHardwareBufferFrame,
) -> NuxStatus {
    with_android_vulkan_video(
        renderer,
        player,
        component_id,
        |state, video, occurrence| {
            let frame = unsafe { frame.as_ref() }.ok_or(NuxStatus::NullArgument)?;
            if frame.struct_size as usize
                != std::mem::size_of::<super::NuxVideoHardwareBufferFrame>()
            {
                return Err(NuxStatus::InvalidStructSize);
            }
            let buffer =
                std::ptr::NonNull::new(frame.hardware_buffer).ok_or(NuxStatus::NullArgument)?;
            let quarter_turns = match frame.rotation_degrees {
                0 => 0,
                90 => 1,
                180 => 2,
                270 => 3,
                _ => return Err(NuxStatus::InvalidArgument),
            };
            let geometry = VideoFrameGeometry {
                crop: [
                    frame.crop_left,
                    frame.crop_top,
                    frame.crop_right,
                    frame.crop_bottom,
                ],
                quarter_turns,
                display: [frame.display_width, frame.display_height],
            };
            if (geometry.display[0] == 0) != (geometry.display[1] == 0) {
                return Err(NuxStatus::InvalidArgument);
            }
            let color = video_color(frame.color_matrix, frame.color_range)?;
            super::video::present_image_target(
                video,
                occurrence,
                frame.generation,
                frame.presentation_seconds,
                || import_hardware_buffer(state, occurrence, component_id, buffer, geometry, color),
            )
        },
    )
}

/// The frame's matrix and range codes, or `None` when both are zero and the
/// driver's suggestion applies. Any other combination is rejected.
fn video_color(matrix: u32, range: u32) -> Result<Option<(u32, u32)>, NuxStatus> {
    match (matrix, range) {
        (0, 0) => Ok(None),
        (1..=3, 1..=2) => Ok(Some((matrix, range))),
        _ => Err(NuxStatus::InvalidArgument),
    }
}

#[cfg(target_os = "android")]
fn import_hardware_buffer(
    state: &mut AndroidVulkanRendererState,
    occurrence: &super::ArtboardOccurrence,
    component_id: usize,
    buffer: std::ptr::NonNull<c_void>,
    geometry: VideoFrameGeometry,
    color: Option<(u32, u32)>,
) -> Result<Rc<dyn nux::RenderImage>, NuxStatus> {
    use nux_renderer::{VideoColor, VideoMatrix};
    let color = color.map(|(matrix, range)| VideoColor {
        matrix: match matrix {
            1 => VideoMatrix::Bt601,
            2 => VideoMatrix::Bt709,
            _ => VideoMatrix::Bt2020,
        },
        full_range: range == 2,
    });
    let buffer_size =
        unsafe { nux_renderer::hardware_buffer_size(buffer) }.ok_or(NuxStatus::RuntimeError)?;
    let (width, height) = geometry
        .display_size(buffer_size)
        .ok_or(NuxStatus::InvalidArgument)?;
    let byte_len = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(NuxStatus::LimitExceeded)?;
    if byte_len > 64 * 1024 * 1024 {
        return Err(NuxStatus::LimitExceeded);
    }
    let mut textures = occurrence.video_frame_textures.borrow_mut();
    let textures = textures.entry(component_id).or_default();
    let mut factory = state.factory.borrow_mut();
    unsafe { factory.import_hardware_buffer(textures, buffer, geometry, color) }.map_err(|error| {
        match error {
            RendererError::InvalidImageUpload(_) | RendererError::InvalidTextureExtent { .. } => {
                NuxStatus::InvalidArgument
            }
            _ => NuxStatus::RuntimeError,
        }
    })
}

/// Host builds of the Android renderer have no hardware buffers.
#[cfg(not(target_os = "android"))]
fn import_hardware_buffer(
    _state: &mut AndroidVulkanRendererState,
    _occurrence: &super::ArtboardOccurrence,
    _component_id: usize,
    _buffer: std::ptr::NonNull<c_void>,
    _geometry: VideoFrameGeometry,
    _color: Option<(u32, u32)>,
) -> Result<Rc<dyn nux::RenderImage>, NuxStatus> {
    Err(NuxStatus::RuntimeError)
}
