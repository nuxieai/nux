//! Host-neutral media bridge. Platform decoders own A/V timing; this surface
//! routes their commands and observations through the live scene occurrence.
use super::*;
use nuxie::video::playback::{Command, SuspensionReason};

/// Explicit assertion that the host has initialized a compatible decoder and
/// renderer. A null capabilities pointer means video is unavailable. This does
/// not perform asset authentication or select/initialize a platform decoder.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxVideoPlaybackCapabilities {
    pub struct_size: u32,
    pub playback_available: u32,
    /// Per embedded video asset; zero permits only external/empty video assets.
    pub max_embedded_bytes: usize,
}
impl Default for NuxVideoPlaybackCapabilities {
    fn default() -> Self {
        Self {
            struct_size: size_of::<Self>() as u32,
            playback_available: 0,
            max_embedded_bytes: 64 * 1024 * 1024,
        }
    }
}
pub(crate) unsafe fn import_limits(
    capabilities: *const NuxVideoPlaybackCapabilities,
) -> Result<FileImportLimits, NuxStatus> {
    if capabilities.is_null() {
        return Ok(FileImportLimits::default());
    }
    let size = unsafe { capabilities.cast::<u32>().read() };
    if !struct_size_supports(size, size_of::<NuxVideoPlaybackCapabilities>()) {
        return Err(NuxStatus::InvalidStructSize);
    }
    let capabilities = unsafe { capabilities.read() };
    if capabilities.playback_available > 1 {
        return Err(NuxStatus::InvalidArgument);
    }
    Ok(FileImportLimits::default()
        .with_video_playback(capabilities.playback_available == 1)
        .with_max_embedded_video_bytes(capabilities.max_embedded_bytes))
}

/// All views passed to this callback are valid only during the callback.
/// Copy source strings/embedded bytes before returning if retaining them.
#[repr(C)]
pub struct NuxVideoInfo {
    pub struct_size: u32,
    pub component_id: usize,
    pub asset_id: u32,
    pub generation: u64,
    /// Opening=0, ready=1, playing=2, paused=3, seeking=4, buffering=5,
    /// ended=6, failed=7, disposed=8.
    pub state: u32,
    pub position_seconds: f64,
    pub volume: f32,
    pub rate: f32,
    pub muted: u32,
    pub wants_play: u32,
    /// Authored audio policy (`Video.audioPolicy`, key `60010`):
    /// `0` = ambient (default: mixes with other audio, obeys silent switch),
    /// `1` = mix (legacy non-interrupting),
    /// `2` = duck (ducks other audio, ignores silent switch),
    /// `3` = exclusive (interrupts other audio, ignores silent switch).
    /// Muted videos never request interrupting audio focus; query
    /// `nux_player_video_state` for `effective_audio_policy`.
    pub audio_policy: u32,
    pub source_key: NuxStringView,
    pub content_type: NuxStringView,
    pub embedded_bytes: NuxByteView,
    /// Authored component name in this player's artboard. Names may be empty or
    /// repeated; hosts must reject ambiguous named targets rather than selecting
    /// the first match. The view is borrowed for the duration of the callback.
    pub component_name: NuxStringView,
    /// Higher priorities win when a host cannot admit every visible decoder.
    pub priority: u32,
    /// Show immediately with poster=0, wait for first frame=1.
    pub readiness: u32,
    /// Definition artboard index in the imported file, not a mounted-instance index.
    pub source_artboard_index: usize,
    /// Definition-local slot used by the signed authored-target inventory.
    pub source_component_id: usize,
}
pub type NuxVideoInfoCallback = Option<unsafe extern "C" fn(*mut c_void, *const NuxVideoInfo)>;

/// One decoder action. Play=0, pause=1, seek=2, rate=3, volume=4,
/// dispose=5. `value` is seconds/rate/volume; seek carries the new generation.
#[repr(C)]
pub struct NuxVideoAction {
    pub kind: u32,
    pub value: f64,
    pub generation: u64,
}
pub type NuxVideoActionCallback = Option<unsafe extern "C" fn(*mut c_void, *const NuxVideoAction)>;

pub(crate) enum VideoTarget<'a> {
    Engine(
        &'a RefCell<engine_backend::EngineOccurrence>,
        nuxie::engine::VideoId,
    ),
}

pub(crate) fn with_video_target<R>(
    player: *const NuxPlayer,
    component_id: usize,
    body: impl FnOnce(VideoTarget<'_>, &ArtboardOccurrence) -> Result<R, NuxStatus>,
) -> Result<R, NuxStatus> {
    let _handle = enter_handle(player, HandleKind::Player)?;
    let player = unsafe { &*player };
    let _occurrence = enter_occurrence(&player.artboard)?;
    if let Some(engine_cell) = player.artboard.engine.as_ref() {
        let vid = u32::try_from(component_id)
            .map(nuxie::engine::VideoId)
            .map_err(|_| NuxStatus::NotFound)?;
        let alive = engine_cell
            .try_borrow()
            .map_err(|_| NuxStatus::ReentrantCall)?
            .player
            .scene
            .videos
            .video(vid)
            .is_some();
        if !alive {
            return Err(NuxStatus::NotFound);
        }
        return body(VideoTarget::Engine(engine_cell, vid), &player.artboard);
    }
    Err(NuxStatus::NotFound)
}

pub(crate) fn status(result: Result<(), NuxStatus>) -> NuxStatus {
    result.err().unwrap_or(NuxStatus::Ok)
}

/// Query decoder demand after advancing the scene. Viewport coordinates are in
/// root-artboard space (undo the host's fit transform first). Includes authored
/// visibility, transforms, ancestor clipping and viewport intersection, even
/// before decoding a frame. Returns 0 or 1; output is unchanged on error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_video_is_visible(
    player: *const NuxPlayer,
    component_id: usize,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    out_visible: *mut u32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        status(with_video_target(
            player,
            component_id,
            |target, occurrence| {
                let _ = &occurrence;
                if out_visible.is_null() {
                    return Err(NuxStatus::NullArgument);
                }
                if ![min_x, min_y, max_x, max_y]
                    .iter()
                    .all(|value| value.is_finite())
                    || min_x > max_x
                    || min_y > max_y
                {
                    return Err(NuxStatus::InvalidArgument);
                }
                let visible = match target {
                    VideoTarget::Engine(engine_cell, vid) => {
                        let engine = engine_cell
                            .try_borrow()
                            .map_err(|_| NuxStatus::ReentrantCall)?;
                        let vp = nuxie::Aabb::new(min_x, min_y, max_x, max_y);
                        engine
                            .player
                            .scene
                            .video_is_visible_in(vid, vp)
                            .ok_or(NuxStatus::NotFound)?
                    }
                };
                unsafe {
                    *out_visible = u32::from(visible);
                }
                Ok(())
            },
        ))
    })
}
pub(crate) fn command(kind: u32, value: f64, reason: u32) -> Result<Command, NuxStatus> {
    Ok(match kind {
        1 => Command::Pause,
        6 if value == 0.0 || value == 1.0 => Command::SuspendReason {
            reason: match reason {
                1 => SuspensionReason::Hidden,
                2 => SuspensionReason::Background,
                4 => SuspensionReason::Interruption,
                8 => SuspensionReason::Resources,
                _ => return Err(NuxStatus::InvalidArgument),
            },
            suspended: value == 1.0,
        },
        7 => Command::Reenter,
        8 => Command::Dispose,
        _ => return Err(NuxStatus::InvalidArgument),
    })
}

/// Enumerate root, nested, and materialized list video occurrences. Root IDs
/// retain their component slots; nested IDs are opaque and never reused within
/// this scene occurrence, shared by its players. Sleeping videos stay addressable
/// for control and report invisible. Removed occurrences reject commands.
/// Definition fields identify authored targets; component_id identifies a mount.
/// Calls are creator-thread affine; callbacks cannot reenter any C API.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_visit_videos(
    player: *const NuxPlayer,
    callback: NuxVideoInfoCallback,
    user_data: *mut c_void,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        status((|| {
            let callback = callback.ok_or(NuxStatus::NullArgument)?;
            let _handle = enter_handle(player, HandleKind::Player)?;
            let player = unsafe { &*player };
            let _occurrence = enter_occurrence(&player.artboard)?;
            if let Some(engine_cell) = player.artboard.engine.as_ref() {
                let engine = engine_cell
                    .try_borrow()
                    .map_err(|_| NuxStatus::ReentrantCall)?;
                return engine.visit_videos(Some(callback), user_data);
            }
            Ok(())
        })())
    })
}

/// Evaluate initial presentation against the live frame and decoded poster.
/// elapsed_seconds is monotonic time since this occurrence began waiting;
/// timeout_seconds must be within 0..=60 and optional must be 0 or 1.
/// Result: waiting=0, video frame=1, poster/optional blank=2, unavailable=3.
/// This query does not mutate playback. For authored wait-mode occurrences,
/// hosts latch the first non-waiting decision; seeks do not restart admission.
/// After choosing wait-mode fallback, stop decoding before drawing the poster.
/// Immediate-mode hosts present without this gate and continue decoding.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_video_readiness(
    player: *const NuxPlayer,
    component_id: usize,
    elapsed_seconds: f64,
    timeout_seconds: f64,
    optional: u32,
    out_readiness: *mut u32,
) -> NuxStatus {
    use nuxie::video::readiness::{FirstFrameGate, Readiness};
    ffi_guard(NuxStatus::RuntimeError, || {
        status(with_video_target(player, component_id, |target, _| {
            if out_readiness.is_null() {
                return Err(NuxStatus::NullArgument);
            }
            if !elapsed_seconds.is_finite() || elapsed_seconds < 0.0 || optional > 1 {
                return Err(NuxStatus::InvalidArgument);
            }
            let result = match target {
                VideoTarget::Engine(engine_cell, vid) => {
                    let engine = engine_cell
                        .try_borrow()
                        .map_err(|_| NuxStatus::ReentrantCall)?;
                    let v = engine
                        .player
                        .scene
                        .videos
                        .video(vid)
                        .ok_or(NuxStatus::NotFound)?;
                    let generation = v.seek_generation;
                    let mut gate = FirstFrameGate::new(
                        generation,
                        0.0,
                        timeout_seconds,
                        v.readiness == 1,
                        optional == 1,
                    )
                    .ok_or(NuxStatus::InvalidArgument)?;
                    let failed = matches!(
                        v.state,
                        nuxie::engine::VideoPlaybackState::Failed
                            | nuxie::engine::VideoPlaybackState::Disposed
                    );
                    let has_frame = !failed && v.frame_image.is_some();
                    let has_poster = engine.player.scene.videos.has_poster_image(vid);
                    match gate.evaluate(generation, elapsed_seconds, has_frame, failed, has_poster)
                    {
                        Readiness::Waiting => 0,
                        Readiness::Frame => 1,
                        Readiness::Poster => 2,
                        Readiness::Unavailable => 3,
                    }
                }
            };
            unsafe {
                *out_readiness = result;
            }
            Ok(())
        }))
    })
}

/// Queue a host decision: pause=1, suspend-reason=6, reenter=7, dispose=8.
/// A suspension value must be 0 or 1. Other command kinds are invalid.
/// Suspension reasons are hidden=1, background=2, interruption=4, resources=8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_video_command(
    player: *const NuxPlayer,
    component_id: usize,
    kind: u32,
    value: f64,
    reason: u32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        status(with_video_target(
            player,
            component_id,
            |target, occurrence| {
                let _cmd = command(kind, value, reason)?;
                match target {
                    VideoTarget::Engine(engine_cell, vid) => {
                        let mut engine = engine_cell
                            .try_borrow_mut()
                            .map_err(|_| NuxStatus::ReentrantCall)?;
                        engine
                            .player
                            .scene
                            .videos
                            .enqueue_host_command(vid, kind, value, reason)
                            .map_err(|()| NuxStatus::InvalidArgument)?
                            .ok_or(NuxStatus::NotFound)?;
                        occurrence.commit_runtime_change(true)
                    }
                }
            },
        ))
    })
}

/// Drain queued commands and apply one decoder observation. Observation kinds:
/// none=0, ready=1 (`value`=duration), playing=2, ended=3, buffering=4,
/// play-blocked=5, failed=6.
/// Stale generations are ignored. Deliver every action
/// synchronously in order; decode callbacks marshal back to the creator thread.
/// A callback is required even when this step happens to emit no actions.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_video_step(
    player: *const NuxPlayer,
    component_id: usize,
    observation: u32,
    generation: u64,
    value: f64,
    callback: NuxVideoActionCallback,
    user_data: *mut c_void,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        status(with_video_target(
            player,
            component_id,
            |target, occurrence| {
                let callback = callback.ok_or(NuxStatus::NullArgument)?;
                if observation > 6 || (observation == 1 && (!value.is_finite() || value < 0.0)) {
                    return Err(NuxStatus::InvalidArgument);
                }
                #[allow(irrefutable_let_patterns)]
                if let VideoTarget::Engine(engine_cell, vid) = target {
                    let (actions, cur_gen, changed) = {
                        let mut engine = engine_cell
                            .try_borrow_mut()
                            .map_err(|_| NuxStatus::ReentrantCall)?;
                        engine
                            .player
                            .scene
                            .videos
                            .step_host_observation(vid, observation, generation, value)
                            .map_err(|()| NuxStatus::InvalidArgument)?
                            .ok_or(NuxStatus::NotFound)?
                    };
                    for action in actions {
                        let action = match action {
                            nuxie::engine::VideoDecoderAction::Play => NuxVideoAction {
                                kind: 0,
                                value: 0.0,
                                generation: cur_gen,
                            },
                            nuxie::engine::VideoDecoderAction::Pause => NuxVideoAction {
                                kind: 1,
                                value: 0.0,
                                generation: cur_gen,
                            },
                            nuxie::engine::VideoDecoderAction::Seek {
                                seconds,
                                generation,
                            } => NuxVideoAction {
                                kind: 2,
                                value: seconds,
                                generation,
                            },
                            nuxie::engine::VideoDecoderAction::Rate(rate) => NuxVideoAction {
                                kind: 3,
                                value: f64::from(rate),
                                generation: cur_gen,
                            },
                            nuxie::engine::VideoDecoderAction::Volume(volume) => NuxVideoAction {
                                kind: 4,
                                value: f64::from(volume),
                                generation: cur_gen,
                            },
                            nuxie::engine::VideoDecoderAction::Dispose => NuxVideoAction {
                                kind: 5,
                                value: 0.0,
                                generation: cur_gen,
                            },
                        };
                        with_platform_callback(|| unsafe { callback(user_data, &action) });
                    }
                    return occurrence.commit_runtime_change(changed);
                }
                unreachable!()
            },
        ))
    })
}

/// Top-row-first opaque SDR RGBA8, or premultiplied RGBA8 sRGB. Caller storage
/// is borrowed for this call only; the renderer owns the uploaded frame.
#[repr(C)]
pub struct NuxVideoFrame {
    pub struct_size: u32,
    pub generation: u64,
    pub presentation_seconds: f64,
    pub width: u32,
    pub height: u32,
    pub row_bytes: u32,
    pub pixels: NuxByteView,
}

/// A decoded video frame held in an Android hardware buffer.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxVideoHardwareBufferFrame {
    /// Must be initialized to `sizeof(NuxVideoHardwareBufferFrame)`.
    pub struct_size: u32,
    pub generation: u64,
    pub presentation_seconds: f64,
    /// Borrowed `AHardwareBuffer*` with `AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE`,
    /// as an `AImageReader` created with that usage hands out. Its producer
    /// must have finished writing it: images from `AImageReader_acquire*Image`
    /// (not the `Async` variants) qualify. The call has finished reading it
    /// when it returns.
    pub hardware_buffer: *mut c_void,
    /// The picture's left, top, right and bottom edges in buffer pixels, as
    /// `AImage_getCropRect` reports; all zero means the whole buffer.
    pub crop_left: u32,
    pub crop_top: u32,
    pub crop_right: u32,
    pub crop_bottom: u32,
    /// Clockwise rotation from buffer to display in degrees: 0, 90, 180 or 270,
    /// such as the video track's rotation metadata.
    pub rotation_degrees: u32,
    /// The size the picture displays at after the rotation, as
    /// `MediaPlayer`'s video size reports it; both zero for the rotated crop.
    /// Video with non-square pixels displays wider or taller than its crop,
    /// and the frame is stretched to this size.
    pub display_width: u32,
    pub display_height: u32,
    /// The Y'CbCr matrix the decoder tags its output with: 1 BT.601, 2 BT.709,
    /// 3 BT.2020, or 0 to use the driver's suggestion, which some drivers get
    /// wrong. Streams without color metadata decode with Android's defaults:
    /// BT.2020 from 4K, BT.601 up to 720x576 and BT.709 between.
    pub color_matrix: u32,
    /// 1 limited range or 2 full range; zero exactly when `color_matrix` is.
    /// Streams without color metadata are limited range.
    pub color_range: u32,
}

#[cfg(any(
    all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")),
    feature = "android-vulkan"
))]
pub(crate) unsafe fn present_frame_target(
    target: VideoTarget<'_>,
    occurrence: &ArtboardOccurrence,
    frame: *const NuxVideoFrame,
    upload: impl FnOnce(u32, u32, u32, &[u8]) -> Result<Box<dyn nuxie::RenderImage>, NuxStatus>,
) -> Result<(), NuxStatus> {
    let frame = unsafe { frame.as_ref() }.ok_or(NuxStatus::NullArgument)?;
    if frame.struct_size as usize != std::mem::size_of::<NuxVideoFrame>() {
        return Err(NuxStatus::InvalidStructSize);
    }
    let required = (frame.row_bytes as usize)
        .checked_mul(frame.height as usize)
        .filter(|size| *size > 0 && *size <= 64 * 1024 * 1024)
        .ok_or(NuxStatus::LimitExceeded)?;
    if frame.width == 0
        || frame
            .width
            .checked_mul(4)
            .is_none_or(|row| row > frame.row_bytes)
        || required != frame.pixels.len
    {
        return Err(NuxStatus::InvalidArgument);
    }
    if frame.pixels.data.is_null() {
        return Err(NuxStatus::NullArgument);
    }
    present_image_target(
        target,
        occurrence,
        frame.generation,
        frame.presentation_seconds,
        || {
            let pixels =
                unsafe { super::borrowed_byte_slice(frame.pixels.data, frame.pixels.len) }?;
            upload(frame.width, frame.height, frame.row_bytes, pixels).map(Rc::from)
        },
    )
}

#[cfg(any(
    all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")),
    feature = "android-vulkan"
))]
pub(crate) fn present_image_target(
    target: VideoTarget<'_>,
    occurrence: &ArtboardOccurrence,
    generation: u64,
    presentation_seconds: f64,
    make_image: impl FnOnce() -> Result<Rc<dyn nuxie::RenderImage>, NuxStatus>,
) -> Result<(), NuxStatus> {
    match target {
        VideoTarget::Engine(engine_cell, vid) => {
            if !presentation_seconds.is_finite() || presentation_seconds < 0.0 {
                return Err(NuxStatus::InvalidArgument);
            }
            let mut err_status: Option<NuxStatus> = None;
            let changed = {
                let mut engine = engine_cell
                    .try_borrow_mut()
                    .map_err(|_| NuxStatus::ReentrantCall)?;
                let changed = match engine.player.scene.videos.present_host_frame(
                    vid,
                    generation,
                    presentation_seconds,
                    || match make_image() {
                        Ok(img) => Ok(img),
                        Err(status) => {
                            err_status = Some(status);
                            Err(())
                        }
                    },
                ) {
                    Ok(Some(changed)) => changed,
                    Ok(None) => return Err(NuxStatus::NotFound),
                    Err(()) => return Err(err_status.unwrap_or(NuxStatus::InvalidArgument)),
                };
                if changed
                    && let Some(node) = engine.player.scene.videos.video(vid).map(|v| v.node)
                    && engine.player.scene.tree.kind(node)
                        == nuxie::engine::tree::NodeKind::ShaderInput
                {
                    let slot_id = engine.player.scene.tree.payload(node);
                    engine.player.scene.shaders.mark_input_owner_dirty(slot_id);
                }
                changed
            };
            occurrence.commit_runtime_change(changed)
        }
    }
}

/// One event consumed from the occurrence's shared event queue. State=0
/// (`state` uses NuxVideoInfo's values), first-frame=1, looped=2,
/// play-blocked=3, error=4, resource-limited=5 (`state` is 1 when limited, 0
/// when restored). Luau nextEvent and this API consume the same queue;
/// hosts should select one event owner and fan out notifications themselves.
#[repr(C)]
pub struct NuxVideoEvent {
    pub kind: u32,
    pub state: u32,
}
/// Return NotFound when no event is pending. Output is written only on Ok.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_video_next_event(
    player: *const NuxPlayer,
    component_id: usize,
    out_event: *mut NuxVideoEvent,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        status(with_video_target(player, component_id, |target, _| {
            if out_event.is_null() {
                return Err(NuxStatus::NullArgument);
            }
            let event = match target {
                VideoTarget::Engine(engine_cell, vid) => {
                    let mut engine = engine_cell
                        .try_borrow_mut()
                        .map_err(|_| NuxStatus::ReentrantCall)?;
                    match engine
                        .player
                        .scene
                        .videos
                        .pop_event(vid)
                        .ok_or(NuxStatus::NotFound)?
                    {
                        nuxie::engine::EngineVideoEvent::State(s) => NuxVideoEvent {
                            kind: 0,
                            state: s as u32,
                        },
                        nuxie::engine::EngineVideoEvent::FirstFrame => {
                            NuxVideoEvent { kind: 1, state: 0 }
                        }
                        nuxie::engine::EngineVideoEvent::Looped => {
                            NuxVideoEvent { kind: 2, state: 0 }
                        }
                        nuxie::engine::EngineVideoEvent::PlayBlocked => {
                            NuxVideoEvent { kind: 3, state: 0 }
                        }
                        nuxie::engine::EngineVideoEvent::Error => {
                            NuxVideoEvent { kind: 4, state: 0 }
                        }
                        nuxie::engine::EngineVideoEvent::ResourceLimited(limited) => {
                            NuxVideoEvent {
                                kind: 5,
                                state: u32::from(limited),
                            }
                        }
                    }
                }
            };
            unsafe {
                *out_event = event;
            }
            Ok(())
        }))
    })
}

/// Extended live playback, poster, audio-policy, and source-generation state
/// for one video occurrence. Strictly additive companion to `NuxVideoInfo`.
/// Initialize `struct_size = sizeof(NuxVideoState)` before calling
/// `nux_player_video_state`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxVideoState {
    pub struct_size: u32,
    /// `1` when an explicit `poster=` asset is authored/attached on this video,
    /// `0` when omitted or cleared (`""`).
    pub has_explicit_poster: u32,
    /// `1` when a decoded poster image is currently available to draw.
    pub has_poster_image: u32,
    /// `1` when a decoded video frame has been presented for the current source.
    pub has_video_frame: u32,
    /// `1` when playback or a seek has begun for the current source generation.
    pub playback_or_seek_started: u32,
    /// `1` when `poster=` is omitted and the host should decode and present
    /// frame 0 once ready even while paused (`autoplay=false` / `paused=true`).
    pub wants_paused_first_frame: u32,
    /// `1` when an explicit authored `poster=` must stay displayed while paused
    /// because playback or a seek has not begun yet.
    pub holds_explicit_poster: u32,
    /// Effective audio policy accounting for `muted` and `volume == 0`:
    /// `0` = ambient (default, non-interrupting, obeys silent switch),
    /// `1` = mix (legacy non-interrupting),
    /// `2` = duck,
    /// `3` = exclusive.
    /// Always `0` when muted or `volume == 0`.
    pub effective_audio_policy: u32,
    /// `1` when `duration_seconds` is known from metadata, `0` before metadata.
    pub has_duration: u32,
    /// `1` when a live `VideoAsset` is currently bound, `0` when cleared (`""`).
    pub has_source: u32,
    /// `1` when looping (`Video.loop`) is enabled, `0` otherwise.
    pub looping: u32,
    /// Reserved for future flags; always `0`.
    pub reserved: u32,
    /// Source duration in seconds when `has_duration == 1`, otherwise `0.0`.
    pub duration_seconds: f64,
    /// Monotonic counter incremented on `replace_source` and `reclaim_decoder`,
    /// never on ordinary seeks or loop wraps.
    pub decoder_generation: u64,
    /// Monotonic counter incremented only when the occurrence's media source
    /// changes (`replace_source` or dynamic `assetId` rebinding).
    pub source_generation: u64,
}
impl Default for NuxVideoState {
    fn default() -> Self {
        Self {
            struct_size: size_of::<Self>() as u32,
            has_explicit_poster: 0,
            has_poster_image: 0,
            has_video_frame: 0,
            playback_or_seek_started: 0,
            wants_paused_first_frame: 0,
            holds_explicit_poster: 0,
            effective_audio_policy: 0,
            has_duration: 0,
            has_source: 0,
            looping: 0,
            reserved: 0,
            duration_seconds: 0.0,
            decoder_generation: 0,
            source_generation: 0,
        }
    }
}

/// Query extended live playback, poster, first-frame, effective audio-policy,
/// duration, and source-generation state for one video occurrence.
/// Initialize `out_state->struct_size = sizeof(NuxVideoState)` before calling.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_video_state(
    player: *const NuxPlayer,
    component_id: usize,
    out_state: *mut NuxVideoState,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        status(with_video_target(player, component_id, |target, _| {
            if out_state.is_null() {
                return Err(NuxStatus::NullArgument);
            }
            let state = match target {
                VideoTarget::Engine(engine_cell, vid) => {
                    let engine = engine_cell
                        .try_borrow()
                        .map_err(|_| NuxStatus::ReentrantCall)?;
                    let v = engine
                        .player
                        .scene
                        .videos
                        .video(vid)
                        .ok_or(NuxStatus::NotFound)?;
                    let has_duration = v.duration.is_finite() && v.duration > 0.0;
                    NuxVideoState {
                        struct_size: size_of::<NuxVideoState>() as u32,
                        has_explicit_poster: u32::from(v.has_explicit_poster()),
                        has_poster_image: u32::from(
                            engine.player.scene.videos.has_poster_image(vid),
                        ),
                        has_video_frame: u32::from(v.frame_image.is_some()),
                        playback_or_seek_started: u32::from(v.playback_or_seek_started),
                        wants_paused_first_frame: u32::from(v.wants_paused_first_frame()),
                        holds_explicit_poster: u32::from(v.holds_explicit_poster()),
                        effective_audio_policy: v.effective_audio_policy(),
                        has_duration: u32::from(has_duration),
                        has_source: u32::from(v.asset_id != u32::MAX),
                        looping: u32::from(v.looping),
                        reserved: 0,
                        duration_seconds: if has_duration { v.duration } else { 0.0 },
                        decoder_generation: v.decoder_generation,
                        source_generation: v.source_generation,
                    }
                }
            };
            unsafe { write_caller_struct(out_state, &state, size_of::<NuxVideoState>()) }
        }))
    })
}

/// Opt-in media event returned by `nux_player_video_next_media_event`.
/// Initialize `struct_size = sizeof(NuxVideoMediaEvent)` before calling.
/// `kind`: `0` = ended, `1` = pause, `2` = playing, `3` = timeupdate
/// (`value` = media time in seconds, throttled ~4 Hz / 250 ms),
/// `4` = durationchange (`value` = duration in seconds).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxVideoMediaEvent {
    pub struct_size: u32,
    pub kind: u32,
    pub value: f64,
}
impl Default for NuxVideoMediaEvent {
    fn default() -> Self {
        Self {
            struct_size: size_of::<Self>() as u32,
            kind: 0,
            value: 0.0,
        }
    }
}

/// Configure which opt-in media events are recorded for one video occurrence.
/// Bitmask flags:
/// - `1 << 0` (`1`): `ended`
/// - `1 << 1` (`2`): `pause`
/// - `1 << 2` (`4`): `playing`
/// - `1 << 3` (`8`): `timeupdate` (throttled ~4 Hz / 250 ms, armed only when set)
/// - `1 << 4` (`16`): `durationchange`
/// Unknown bits are rejected with `NuxStatus::InvalidArgument`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_video_set_event_mask(
    player: *const NuxPlayer,
    component_id: usize,
    mask: u32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        status(with_video_target(
            player,
            component_id,
            |target, _| match target {
                VideoTarget::Engine(engine_cell, vid) => {
                    let mut engine = engine_cell
                        .try_borrow_mut()
                        .map_err(|_| NuxStatus::ReentrantCall)?;
                    engine
                        .player
                        .scene
                        .videos
                        .set_media_event_mask(vid, mask)
                        .map_err(|()| NuxStatus::InvalidArgument)?
                        .ok_or(NuxStatus::NotFound)
                }
            },
        ))
    })
}

/// Pop the next opt-in media event armed by `nux_player_video_set_event_mask`.
/// Initialize `out_event->struct_size = sizeof(NuxVideoMediaEvent)` before calling.
/// Returns `NuxStatus::NotFound` when no media event is pending; output is
/// unchanged on error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_video_next_media_event(
    player: *const NuxPlayer,
    component_id: usize,
    out_event: *mut NuxVideoMediaEvent,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        status(with_video_target(player, component_id, |target, _| {
            if out_event.is_null() {
                return Err(NuxStatus::NullArgument);
            }
            let caller_size = unsafe { out_event.cast::<u32>().read() };
            if !struct_size_supports(caller_size, size_of::<NuxVideoMediaEvent>()) {
                return Err(NuxStatus::InvalidStructSize);
            }
            let event = match target {
                VideoTarget::Engine(engine_cell, vid) => {
                    let mut engine = engine_cell
                        .try_borrow_mut()
                        .map_err(|_| NuxStatus::ReentrantCall)?;
                    match engine
                        .player
                        .scene
                        .videos
                        .pop_media_event(vid)
                        .ok_or(NuxStatus::NotFound)?
                    {
                        nuxie::engine::EngineVideoMediaEvent::Ended => NuxVideoMediaEvent {
                            struct_size: size_of::<NuxVideoMediaEvent>() as u32,
                            kind: 0,
                            value: 0.0,
                        },
                        nuxie::engine::EngineVideoMediaEvent::Pause => NuxVideoMediaEvent {
                            struct_size: size_of::<NuxVideoMediaEvent>() as u32,
                            kind: 1,
                            value: 0.0,
                        },
                        nuxie::engine::EngineVideoMediaEvent::Playing => NuxVideoMediaEvent {
                            struct_size: size_of::<NuxVideoMediaEvent>() as u32,
                            kind: 2,
                            value: 0.0,
                        },
                        nuxie::engine::EngineVideoMediaEvent::TimeUpdate(seconds) => {
                            NuxVideoMediaEvent {
                                struct_size: size_of::<NuxVideoMediaEvent>() as u32,
                                kind: 3,
                                value: seconds,
                            }
                        }
                        nuxie::engine::EngineVideoMediaEvent::DurationChange(seconds) => {
                            NuxVideoMediaEvent {
                                struct_size: size_of::<NuxVideoMediaEvent>() as u32,
                                kind: 4,
                                value: seconds,
                            }
                        }
                    }
                }
            };
            unsafe { write_caller_struct(out_event, &event, size_of::<NuxVideoMediaEvent>()) }
        }))
    })
}

/// Plain text cue; [start,end) is in the video's media timeline. Text is copied
/// during installation. Markup interpretation belongs to the caption importer.
#[repr(C)]
pub struct NuxVideoCaptionCue {
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub text: NuxStringView,
}
pub type NuxVideoCaptionCallback =
    Option<unsafe extern "C" fn(*mut c_void, NuxStringView, NuxStringView)>;

/// Atomically replace captions with bounded owned cues. Empty input clears the
/// track. Validation failure preserves the old track. Supply a language tag;
/// callers render the projected plain text and expose it through accessibility.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_video_set_captions(
    player: *const NuxPlayer,
    component_id: usize,
    language: NuxStringView,
    cues: *const NuxVideoCaptionCue,
    count: usize,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        status(with_video_target(
            player,
            component_id,
            |target, occurrence| {
                use nuxie::video::captions::{CaptionTrack, Cue};
                if count > 100_000 || language.len > 256 {
                    return Err(NuxStatus::LimitExceeded);
                }
                if count != 0 && cues.is_null() {
                    return Err(NuxStatus::NullArgument);
                }
                let language = with_utf8_view(language, str::to_owned)?;
                let input = unsafe { super::borrowed_slice(cues, count) }?;
                let mut total = 0usize;
                let mut owned = Vec::with_capacity(count);
                for cue in input {
                    total = total
                        .checked_add(cue.text.len)
                        .filter(|n| *n <= 8 * 1024 * 1024)
                        .ok_or(NuxStatus::LimitExceeded)?;
                    owned.push(Cue {
                        start: cue.start_seconds,
                        end: cue.end_seconds,
                        text: with_utf8_view(cue.text, str::to_owned)?,
                    });
                }
                match target {
                    VideoTarget::Engine(engine_cell, vid) => {
                        // Reuse CaptionTrack validation so start/end/order rules match exactly.
                        if !owned.is_empty() {
                            CaptionTrack::new(language.clone(), owned.clone())
                                .map_err(|_| NuxStatus::InvalidArgument)?;
                        }
                        let engine_cues: Vec<nuxie::engine::EngineCaptionCue> = owned
                            .into_iter()
                            .map(|c| nuxie::engine::EngineCaptionCue {
                                start: c.start,
                                end: c.end,
                                text: c.text,
                            })
                            .collect();
                        let lang = if engine_cues.is_empty() {
                            String::new()
                        } else {
                            language
                        };
                        let mut engine = engine_cell
                            .try_borrow_mut()
                            .map_err(|_| NuxStatus::ReentrantCall)?;
                        engine
                            .player
                            .scene
                            .videos
                            .set_caption_track(vid, lang, engine_cues)
                            .ok_or(NuxStatus::NotFound)?;
                        occurrence.commit_runtime_change(true)
                    }
                }
            },
        ))
    })
}

/// Synchronously visit the current caption language and text. Views live only
/// during the callback; copy them before returning. This never consumes cues.
/// Seek, pause and independent occurrences use the same playback clock as Luau.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_video_caption(
    player: *const NuxPlayer,
    component_id: usize,
    callback: NuxVideoCaptionCallback,
    user_data: *mut c_void,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        status(with_video_target(player, component_id, |target, _| {
            let callback = callback.ok_or(NuxStatus::NullArgument)?;
            let (language, text) = match target {
                VideoTarget::Engine(engine_cell, vid) => {
                    let engine = engine_cell
                        .try_borrow()
                        .map_err(|_| NuxStatus::ReentrantCall)?;
                    let (lang, txt) = engine
                        .player
                        .scene
                        .videos
                        .active_caption(vid)
                        .ok_or(NuxStatus::NotFound)?;
                    (lang.to_owned(), txt)
                }
            };
            with_platform_callback(|| unsafe {
                callback(
                    user_data,
                    NuxStringView {
                        data: language.as_ptr().cast(),
                        len: language.len(),
                    },
                    NuxStringView {
                        data: text.as_ptr().cast(),
                        len: text.len(),
                    },
                )
            });
            Ok(())
        }))
    })
}

/// Set the loop interval in seconds. Start is inclusive, end exclusive; zero
/// end means source duration. Loop start and end are written atomically.
/// The loop property controls whether looping is enabled.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_video_set_loop_range(
    player: *const NuxPlayer,
    component_id: usize,
    start_seconds: f64,
    end_seconds: f64,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        status(with_video_target(
            player,
            component_id,
            |target, occurrence| match target {
                VideoTarget::Engine(engine_cell, vid) => {
                    let mut engine = engine_cell
                        .try_borrow_mut()
                        .map_err(|_| NuxStatus::ReentrantCall)?;
                    engine
                        .player
                        .scene
                        .videos
                        .set_loop_range(vid, start_seconds, end_seconds)
                        .map_err(|()| NuxStatus::InvalidArgument)?
                        .ok_or(NuxStatus::NotFound)?;
                    occurrence.commit_runtime_change(true)
                }
            },
        ))
    })
}
