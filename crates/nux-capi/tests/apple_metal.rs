#![cfg(all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")))]
#![allow(
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    reason = "Apple ABI integration tests use bounded dimensions and explicit FFI assertions"
)]

use nux_capi::*;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2_core_foundation::CGSize;
use objc2_metal::{MTLBuffer, MTLDevice, MTLPixelFormat, MTLResourceOptions};
use objc2_quartz_core::CAMetalLayer;
use std::ffi::c_void;
use std::ptr;

const ARTBOARD_SIZE: u32 = 64;
const FILL_ARGB: u32 = 0xff20_c040;

fn mount_solid_rect(player: *mut NuxPlayer, width: f32, height: f32, argb: u32) {
    struct MountRect {
        bytes: Vec<u8>,
        applied: bool,
    }

    unsafe extern "C" fn drive(
        context: *mut c_void,
        round: *const NuxPlayerDriverRound,
        writer: *mut NuxSceneWriter,
    ) -> NuxStatus {
        let state = unsafe { &mut *context.cast::<MountRect>() };
        if unsafe { (*round).index } != 0 || state.applied {
            return NuxStatus::Ok;
        }
        state.applied = true;
        let mut root: NuxSceneObject = unsafe { std::mem::zeroed() };
        root.struct_size = std::mem::size_of::<NuxSceneObject>() as u32;
        root.object_kind = NUX_SCENE_COMMAND_OBJECT_LOADED;
        root.local_id = 0;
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

    let mut state = MountRect {
        bytes: runtime_test_support::nxcb_wire::solid_rect_batch(
            NUX_SCENE_COMMAND_SCHEMA_DIGEST,
            width,
            height,
            argb,
        ),
        applied: false,
    };
    let driver = NuxPlayerDriver {
        struct_size: std::mem::size_of::<NuxPlayerDriver>() as u32,
        context: ptr::from_mut(&mut state).cast(),
        drive: Some(drive),
        release: None,
    };
    assert_eq!(
        unsafe { nux_player_driver_set(player, &driver) },
        NuxStatus::Ok
    );
    assert!(scheduling(player, 0.0).render_required);
    assert_eq!(unsafe { nux_player_driver_clear(player) }, NuxStatus::Ok);
    assert!(state.applied);
}

unsafe fn assert_result(result: *mut NuxCapiResult, expected: NuxStatus) {
    assert!(!result.is_null());
    let mut status = NuxStatus::Ok;
    assert_eq!(
        unsafe { nux_capi_result_status(result, &raw mut status) },
        NuxStatus::Ok
    );
    let mut diagnostic = NuxCapiDiagnosticView::default();
    assert_eq!(
        unsafe { nux_capi_result_diagnostic(result, &raw mut diagnostic) },
        NuxStatus::Ok
    );
    let message = if diagnostic.message.data.is_null() {
        String::new()
    } else {
        let bytes = unsafe {
            std::slice::from_raw_parts(diagnostic.message.data.cast::<u8>(), diagnostic.message.len)
        };
        String::from_utf8_lossy(bytes).into_owned()
    };
    assert_eq!(status, expected, "C API diagnostic: {message}");
    assert_eq!(unsafe { nux_capi_result_free(result) }, NuxStatus::Ok);
}

fn player_retaining_released_empty_owners(
    renderer: *mut NuxRenderer,
    width: f32,
    height: f32,
) -> *mut NuxPlayer {
    let mut file = ptr::null_mut();
    let mut result = ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_file_new_empty_metal(renderer, width, height, &raw mut file, &raw mut result)
        },
        NuxStatus::Ok
    );
    unsafe { assert_result(result, NuxStatus::Ok) };
    let mut artboard = ptr::null_mut();
    assert_eq!(
        unsafe { nux_artboard_instance_new(file, 0, &raw mut artboard) },
        NuxStatus::Ok
    );
    let mut player = ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_static(artboard, &raw mut player) },
        NuxStatus::Ok
    );
    assert!(
        scheduling(player, 0.0).render_required,
        "initial step requires presentation"
    );
    assert_eq!(
        unsafe { nux_artboard_instance_free(artboard) },
        NuxStatus::Ok
    );
    assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
    player
}

fn renderer(width: u32, height: u32) -> *mut NuxRenderer {
    let mut renderer = ptr::null_mut();
    let mut result = ptr::null_mut();
    assert_eq!(
        unsafe { nux_renderer_new_metal(width, height, &raw mut renderer, &raw mut result) },
        NuxStatus::Ok
    );
    unsafe { assert_result(result, NuxStatus::Ok) };
    renderer
}

fn layer(renderer: *mut NuxRenderer, width: u32, height: u32) -> Retained<CAMetalLayer> {
    let mut device_pointer = ptr::null_mut();
    let mut result = ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_renderer_copy_metal_device(renderer, &raw mut device_pointer, &raw mut result)
        },
        NuxStatus::Ok
    );
    unsafe { assert_result(result, NuxStatus::Ok) };
    let device: Retained<ProtocolObject<dyn MTLDevice>> =
        unsafe { Retained::from_raw(device_pointer.cast()).expect("copied +1 MTLDevice") };
    let layer = CAMetalLayer::new();
    layer.setDevice(Some(&device));
    layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
    layer.setFramebufferOnly(true);
    layer.setDrawableSize(CGSize::new(width.into(), height.into()));
    layer.setMaximumDrawableCount(2);
    layer.setAllowsNextDrawableTimeout(true);
    layer
}

fn live_metal_test_required() -> bool {
    std::env::var_os("NUXIE_REQUIRE_LIVE_METAL_TESTS").as_deref() == Some(std::ffi::OsStr::new("1"))
}

fn readable_layer(renderer: *mut NuxRenderer, width: u32, height: u32) -> Retained<CAMetalLayer> {
    let layer = layer(renderer, width, height);
    layer.setFramebufferOnly(false);
    layer
}

fn operation(state: NuxMetalDrawableState, drawable: *mut c_void) -> NuxMetalRenderOperation {
    NuxMetalRenderOperation {
        drawable_state: state,
        drawable,
        clear_color: 0xff11_2233,
        ..NuxMetalRenderOperation::default()
    }
}

unsafe fn render(
    renderer: *mut NuxRenderer,
    player: *mut NuxPlayer,
    mut operation: NuxMetalRenderOperation,
    expected: NuxStatus,
) -> NuxRendererOutcome {
    let mut outcome = NuxRendererOutcome::default();
    let mut result = ptr::dangling_mut();
    let status = unsafe {
        nux_renderer_render_player(
            renderer,
            player,
            &raw mut operation,
            &raw mut outcome,
            &raw mut result,
        )
    };
    if status != expected {
        unsafe { assert_result(result, expected) };
    }
    assert_eq!(status, expected);
    if expected == NuxStatus::Ok {
        // The per-frame result slot is failure-only and allocation-free.
        assert!(result.is_null());
    } else {
        unsafe { assert_result(result, expected) };
    }
    outcome
}

fn scheduling(player: *mut NuxPlayer, elapsed_seconds: f32) -> NuxPlayerSchedulingInfo {
    let operation = NuxPlayerStep {
        elapsed_seconds,
        ..NuxPlayerStep::default()
    };
    let mut result = ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_step(player, &operation, &raw mut result) },
        NuxStatus::Ok
    );
    let mut scheduling = NuxPlayerSchedulingInfo::default();
    assert_eq!(
        unsafe { nux_player_step_result_scheduling(result, &raw mut scheduling) },
        NuxStatus::Ok
    );
    assert_eq!(
        unsafe { nux_player_step_result_free(result) },
        NuxStatus::Ok
    );
    scheduling
}

#[test]
fn presented_frame_readback_survives_drawable_and_renderer_retirement() {
    autoreleasepool(|_| {
        let renderer = renderer(ARTBOARD_SIZE, ARTBOARD_SIZE);
        let mut file = ptr::null_mut();
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_file_new_empty_metal(
                    renderer,
                    ARTBOARD_SIZE as f32,
                    ARTBOARD_SIZE as f32,
                    &raw mut file,
                    &raw mut result,
                )
            },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };
        let mut artboard = ptr::null_mut();
        let mut player = ptr::null_mut();
        assert_eq!(
            unsafe { nux_artboard_instance_new(file, 0, &raw mut artboard) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { nux_player_new_static(artboard, &raw mut player) },
            NuxStatus::Ok
        );
        mount_solid_rect(
            player,
            ARTBOARD_SIZE as f32,
            ARTBOARD_SIZE as f32,
            FILL_ARGB,
        );
        let surface = readable_layer(renderer, ARTBOARD_SIZE, ARTBOARD_SIZE);
        let drawable = surface
            .nextDrawable()
            .expect("live Metal drawable for readback");
        let device = surface.device().expect("Metal device");
        let stride = 512; // Includes padding beyond the 64 BGRA pixels.
        let length = stride * ARTBOARD_SIZE as usize;
        let buffer = device
            .newBufferWithLength_options(length, MTLResourceOptions::StorageModeShared)
            .expect("shared readback buffer");
        unsafe { ptr::write_bytes(buffer.contents().as_ptr().cast::<u8>(), 0xa5, length) };
        let mut request = operation(
            NUX_METAL_DRAWABLE_STATE_AVAILABLE,
            Retained::as_ptr(&drawable).cast_mut().cast(),
        );
        request.readback_buffer = Retained::as_ptr(&buffer).cast_mut().cast();
        request.readback_bytes_per_row = stride;
        for invalid_stride in [0, 255, 1024, usize::MAX - 255] {
            let mut invalid = request;
            invalid.readback_bytes_per_row = invalid_stride;
            unsafe { render(renderer, player, invalid, NuxStatus::InvalidArgument) };
        }
        let private = device
            .newBufferWithLength_options(length, MTLResourceOptions::StorageModePrivate)
            .expect("private buffer for validation");
        let mut invalid = request;
        invalid.readback_buffer = Retained::as_ptr(&private).cast_mut().cast();
        unsafe { render(renderer, player, invalid, NuxStatus::InvalidArgument) };
        let opaque_surface = layer(renderer, ARTBOARD_SIZE, ARTBOARD_SIZE);
        let opaque = opaque_surface
            .nextDrawable()
            .expect("framebuffer-only drawable");
        invalid = request;
        invalid.drawable = Retained::as_ptr(&opaque).cast_mut().cast();
        unsafe { render(renderer, player, invalid, NuxStatus::InvalidArgument) };
        drop(opaque);
        drop(opaque_surface);
        let mut skipped = request;
        skipped.drawable_state = NUX_METAL_DRAWABLE_STATE_TIMEOUT;
        skipped.drawable = ptr::null_mut();
        let outcome = unsafe { render(renderer, player, skipped, NuxStatus::Ok) };
        assert_eq!(
            outcome.disposition,
            NUX_RENDERER_DISPOSITION_SKIPPED_TIMEOUT
        );
        let unchanged =
            unsafe { std::slice::from_raw_parts(buffer.contents().as_ptr().cast::<u8>(), length) };
        assert!(
            unchanged.iter().all(|byte| *byte == 0xa5),
            "Rejected/skipped capture must not touch caller storage"
        );
        let outcome = unsafe { render(renderer, player, request, NuxStatus::Ok) };
        assert_eq!(outcome.disposition, NUX_RENDERER_DISPOSITION_PRESENTED);
        assert!(outcome.draw_calls > 0);
        drop(drawable);
        drop(surface);
        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { nux_artboard_instance_free(artboard) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
        let pixels =
            unsafe { std::slice::from_raw_parts(buffer.contents().as_ptr().cast::<u8>(), length) };
        let center = ARTBOARD_SIZE as usize / 2 * stride + ARTBOARD_SIZE as usize / 2 * 4;
        // Drawn rectangle FILL_ARGB (0xff20_c040) in BGRA8Unorm is [0x40, 0xc0, 0x20, 0xff],
        // proving drawn scene content overwrote clear color 0xff11_2233.
        assert_eq!(&pixels[center..center + 4], &[0x40, 0xc0, 0x20, 0xff]);
        for row in 0..ARTBOARD_SIZE as usize {
            assert!(
                pixels[row * stride + ARTBOARD_SIZE as usize * 4..(row + 1) * stride]
                    .iter()
                    .all(|byte| *byte == 0xa5),
                "row padding must remain untouched"
            );
        }
    });
}

#[test]
fn consecutive_present_frames_pipeline_and_deliver_every_completion_callback() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    thread_local! {
        static RENDER_CALL_ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    struct PipelinedCompletionProbe {
        calls: AtomicUsize,
        inline: AtomicBool,
    }

    unsafe extern "C" fn pipelined_completion(context: *mut c_void) {
        let probe = unsafe { Arc::from_raw(context.cast::<PipelinedCompletionProbe>()) };
        RENDER_CALL_ACTIVE.with(|active| {
            if active.get() {
                probe.inline.store(true, Ordering::Release);
            }
        });
        probe.calls.fetch_add(1, Ordering::Release);
    }

    autoreleasepool(|_| {
        let required = live_metal_test_required();
        let mut renderer = ptr::null_mut();
        let mut result = ptr::null_mut();
        let create_status = unsafe {
            nux_renderer_new_metal(
                ARTBOARD_SIZE,
                ARTBOARD_SIZE,
                &raw mut renderer,
                &raw mut result,
            )
        };
        if create_status != NuxStatus::Ok && !required {
            if !result.is_null() {
                assert_eq!(unsafe { nux_capi_result_free(result) }, NuxStatus::Ok);
            }
            return;
        }
        assert_eq!(create_status, NuxStatus::Ok);
        unsafe { assert_result(result, NuxStatus::Ok) };

        let mut file = ptr::null_mut();
        result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_file_new_empty_metal(
                    renderer,
                    ARTBOARD_SIZE as f32,
                    ARTBOARD_SIZE as f32,
                    &raw mut file,
                    &raw mut result,
                )
            },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };
        let mut artboard = ptr::null_mut();
        let mut player = ptr::null_mut();
        assert_eq!(
            unsafe { nux_artboard_instance_new(file, 0, &raw mut artboard) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { nux_player_new_static(artboard, &raw mut player) },
            NuxStatus::Ok
        );
        mount_solid_rect(
            player,
            ARTBOARD_SIZE as f32,
            ARTBOARD_SIZE as f32,
            FILL_ARGB,
        );

        let surface = layer(renderer, ARTBOARD_SIZE, ARTBOARD_SIZE);
        surface.setMaximumDrawableCount(3);
        let probe = Arc::new(PipelinedCompletionProbe {
            calls: AtomicUsize::new(0),
            inline: AtomicBool::new(false),
        });
        const FRAMES: usize = 6;
        let mut submitted = 0_usize;
        for frame_index in 0..FRAMES {
            // Drain each frame's autoreleased `CAMetalDrawable` promptly so
            // the 3-drawable `CAMetalLayer` pool can recycle across all 6 frames.
            let presented = autoreleasepool(|_| {
                let Some(drawable) = surface.nextDrawable() else {
                    assert!(
                        !required && frame_index == 0,
                        "live Metal drawable became unavailable on frame {frame_index}"
                    );
                    return false;
                };
                let mut request = operation(
                    NUX_METAL_DRAWABLE_STATE_AVAILABLE,
                    Retained::as_ptr(&drawable).cast_mut().cast(),
                );
                request.completion_context = Arc::into_raw(Arc::clone(&probe)).cast_mut().cast();
                request.completion_callback = Some(pipelined_completion);
                RENDER_CALL_ACTIVE.with(|active| active.set(true));
                let outcome = unsafe { render(renderer, player, request, NuxStatus::Ok) };
                RENDER_CALL_ACTIVE.with(|active| active.set(false));
                assert_eq!(outcome.disposition, NUX_RENDERER_DISPOSITION_PRESENTED);
                assert!(outcome.draw_calls > 0);
                true
            });
            if !presented {
                break;
            }
            submitted += 1;
        }
        if submitted > 0 {
            assert_eq!(
                submitted, FRAMES,
                "once drawables are available, all {FRAMES} pipelined frames must submit"
            );
        }

        // Resize drains any in-flight GPU work cleanly without deadlocking.
        let mut resize_outcome = NuxRendererOutcome::default();
        result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_renderer_resize(
                    renderer,
                    ARTBOARD_SIZE * 2,
                    ARTBOARD_SIZE * 2,
                    &raw mut resize_outcome,
                    &raw mut result,
                )
            },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };

        let deadline = Instant::now() + Duration::from_secs(5);
        while probe.calls.load(Ordering::Acquire) < submitted && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(
            probe.calls.load(Ordering::Acquire),
            submitted,
            "every pipelined present frame must invoke its completion callback once"
        );
        assert!(
            !probe.inline.load(Ordering::Acquire),
            "present completion callbacks must never run inline on the render call stack"
        );

        assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { nux_artboard_instance_free(artboard) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
    });
}

#[test]
fn native_c_renderer_lifecycle_preserves_player_domain_and_player_lifetimes() {
    autoreleasepool(|_| {
        let first = renderer(4, 3);
        let mut player = player_retaining_released_empty_owners(first, 4.0, 3.0);
        let second = renderer(4, 3);
        let initial_scheduling = scheduling(player, 0.0);
        assert!(initial_scheduling.render_required);

        // Caller-reported availability skips never bind the occurrence.
        let outcome = unsafe {
            render(
                first,
                player,
                operation(NUX_METAL_DRAWABLE_STATE_TIMEOUT, ptr::null_mut()),
                NuxStatus::Ok,
            )
        };
        assert_eq!(
            outcome.disposition,
            NUX_RENDERER_DISPOSITION_SKIPPED_TIMEOUT
        );
        let after_timeout = scheduling(player, 1.0);
        assert!(after_timeout.render_required);
        assert_eq!(
            after_timeout.render_revision,
            initial_scheduling.render_revision
        );
        let outcome = unsafe {
            render(
                second,
                player,
                operation(NUX_METAL_DRAWABLE_STATE_OCCLUDED, ptr::null_mut()),
                NuxStatus::Ok,
            )
        };
        assert_eq!(
            outcome.disposition,
            NUX_RENDERER_DISPOSITION_SKIPPED_OCCLUDED
        );

        let first_layer = layer(first, 4, 3);
        let first_drawable = first_layer.nextDrawable().expect("first drawable");
        let first_pointer = Retained::as_ptr(&first_drawable).cast_mut().cast();
        let outcome = unsafe {
            render(
                first,
                player,
                operation(NUX_METAL_DRAWABLE_STATE_AVAILABLE, first_pointer),
                NuxStatus::Ok,
            )
        };
        assert_eq!(outcome.disposition, NUX_RENDERER_DISPOSITION_PRESENTED);
        let after_present = scheduling(player, 1.0);
        assert!(!after_present.render_required);
        assert_eq!(
            after_present.render_revision,
            initial_scheduling.render_revision
        );
        assert_eq!(unsafe { nux_renderer_free(first) }, NuxStatus::Ok);

        // The player's retained domain outlives its public renderer handle; a
        // different domain stays rejected. Recovery is a fresh File/session.
        let second_layer = layer(second, 4, 3);
        let second_drawable = second_layer.nextDrawable().expect("second drawable");
        let second_pointer = Retained::as_ptr(&second_drawable).cast_mut().cast();
        unsafe {
            render(
                second,
                player,
                operation(NUX_METAL_DRAWABLE_STATE_AVAILABLE, second_pointer),
                NuxStatus::HandleMismatch,
            );
        }
        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        player = player_retaining_released_empty_owners(second, 4.0, 3.0);
        let after_domain_reset = scheduling(player, 1.0);
        assert!(after_domain_reset.render_required);
        assert_ne!(after_domain_reset.render_revision, 0);

        let second_drawable = second_layer.nextDrawable().expect("reset drawable");
        let second_pointer = Retained::as_ptr(&second_drawable).cast_mut().cast();
        let outcome = unsafe {
            render(
                second,
                player,
                operation(NUX_METAL_DRAWABLE_STATE_AVAILABLE, second_pointer),
                NuxStatus::Ok,
            )
        };
        assert_eq!(outcome.disposition, NUX_RENDERER_DISPOSITION_PRESENTED);
        let before_reattach = scheduling(player, 1.0);
        assert!(!before_reattach.render_required);

        // A live drawable with incompatible texture dimensions is rejected
        // deterministically before presentation.
        let wrong_layer = layer(second, 5, 3);
        let wrong_drawable = wrong_layer.nextDrawable().expect("wrong-sized drawable");
        let wrong_pointer = Retained::as_ptr(&wrong_drawable).cast_mut().cast();
        unsafe {
            render(
                second,
                player,
                operation(NUX_METAL_DRAWABLE_STATE_AVAILABLE, wrong_pointer),
                NuxStatus::InvalidArgument,
            );
        }

        let mut control_outcome = NuxRendererOutcome::default();
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe { nux_renderer_detach(second, &raw mut control_outcome, &raw mut result) },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };
        result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_renderer_reattach(second, 4, 3, &raw mut control_outcome, &raw mut result)
            },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };
        assert_eq!(
            control_outcome.disposition,
            NUX_RENDERER_DISPOSITION_RECREATED
        );
        assert_eq!(
            unsafe { nux_player_acknowledge_presented(player, before_reattach.render_revision) },
            NuxStatus::HandleMismatch,
            "reattach invalidates an in-flight occurrence revision"
        );

        let replacement_layer = layer(second, 4, 3);
        let drawable = replacement_layer
            .nextDrawable()
            .expect("replacement drawable");
        let pointer = Retained::as_ptr(&drawable).cast_mut().cast();
        unsafe {
            render(
                second,
                player,
                operation(NUX_METAL_DRAWABLE_STATE_AVAILABLE, pointer),
                NuxStatus::HandleMismatch,
            );
        }
        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        player = player_retaining_released_empty_owners(second, 4.0, 3.0);

        // Zero-sized surfaces are bounded without drawable acquisition.
        result = ptr::null_mut();
        assert_eq!(
            unsafe { nux_renderer_resize(second, 0, 0, &raw mut control_outcome, &raw mut result) },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };
        let outcome = unsafe {
            render(
                second,
                player,
                operation(NUX_METAL_DRAWABLE_STATE_TIMEOUT, ptr::null_mut()),
                NuxStatus::Ok,
            )
        };
        assert_eq!(
            outcome.disposition,
            NUX_RENDERER_DISPOSITION_SKIPPED_ZERO_SIZE
        );
        assert!(scheduling(player, 1.0).render_required);

        assert_eq!(unsafe { nux_renderer_free(second) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
    });
}

#[test]
fn every_dual_output_renderer_api_rejects_aliasing_before_mutation() {
    let mut shared = ptr::dangling_mut::<NuxCapiResult>();
    let slot = &raw mut shared;
    assert_eq!(
        unsafe { nux_renderer_new_metal(1, 1, slot.cast(), slot) },
        NuxStatus::InvalidArgument
    );
    assert!(shared.is_null());

    let renderer = renderer(2, 2);
    macro_rules! assert_alias_rejected {
        ($call:expr) => {{
            shared = ptr::dangling_mut();
            assert_eq!($call, NuxStatus::InvalidArgument);
            assert!(shared.is_null());
        }};
    }
    assert_alias_rejected!(unsafe { nux_renderer_copy_metal_device(renderer, slot.cast(), slot) });
    assert_alias_rejected!(unsafe { nux_renderer_info(renderer, slot.cast(), slot) });
    assert_alias_rejected!(unsafe { nux_renderer_resize(renderer, 2, 2, slot.cast(), slot) });
    assert_alias_rejected!(unsafe { nux_renderer_detach(renderer, slot.cast(), slot) });
    assert_alias_rejected!(unsafe { nux_renderer_reattach(renderer, 2, 2, slot.cast(), slot) });
    assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
}

fn apply_nxcb_batch(player: *mut NuxPlayer, bytes: Vec<u8>) {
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
        root.local_id = 0;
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
    assert_eq!(
        unsafe { nux_player_driver_set(player, &driver) },
        NuxStatus::Ok
    );
    let _ = scheduling(player, 0.0);
    assert_eq!(unsafe { nux_player_driver_clear(player) }, NuxStatus::Ok);
    assert!(state.applied);
}

fn render_and_readback_bgra(
    renderer: *mut NuxRenderer,
    player: *mut NuxPlayer,
    size: u32,
    clear_color: u32,
) -> (Vec<u8>, usize) {
    let surface = readable_layer(renderer, size, size);
    let drawable = surface
        .nextDrawable()
        .expect("live Metal drawable for readback");
    let device = surface.device().expect("Metal device");
    let stride = 512usize;
    let length = stride * size as usize;
    let buffer = device
        .newBufferWithLength_options(length, MTLResourceOptions::StorageModeShared)
        .expect("shared readback buffer");
    let mut request = operation(
        NUX_METAL_DRAWABLE_STATE_AVAILABLE,
        Retained::as_ptr(&drawable).cast_mut().cast(),
    );
    request.clear_color = clear_color;
    request.readback_buffer = Retained::as_ptr(&buffer).cast_mut().cast();
    request.readback_bytes_per_row = stride;
    let outcome = unsafe { render(renderer, player, request, NuxStatus::Ok) };
    assert_eq!(outcome.disposition, NUX_RENDERER_DISPOSITION_PRESENTED);
    let pixels =
        unsafe { std::slice::from_raw_parts(buffer.contents().as_ptr().cast::<u8>(), length) }
            .to_vec();
    (pixels, stride)
}

#[cfg(feature = "apple-authored-msl")]
#[test]
fn translucent_container_with_partial_shader_isolates_group_opacity_on_metal() {
    use primer_folder::{ShaderGeometryKind, ShaderHookKind, compile_hook_shader_asset};
    use runtime_test_support::nxcb_wire::{WireCommandBuffer, WireObjectRef};

    const LAYOUT_COMPONENT: u16 = 409;
    const LAYOUT_CSS_STYLE: u16 = 61000;
    const DISPLAY: u16 = 61000;
    const POSITION: u16 = 61002;
    const WIDTH_KIND: u16 = 61021;
    const HEIGHT_KIND: u16 = 61024;
    const INSET_TOP_KIND: u16 = 61051;
    const PROP_OPACITY: u16 = 18;
    const FILL: u16 = 20;
    const SOLID_COLOR: u16 = 18;
    const SOLID_COLOR_VALUE: u16 = 37;
    const TYPE_SHADER_DRAWABLE: u16 = 63000;
    const PROP_SHADER_DRAWABLE_ASSET_ID: u16 = 63000;

    // Left half outputs the exact opaque red of the container fill (testing zero edge
    // discontinuity across the shader boundary); right half outputs distinct opaque green
    // (proving the ORE shader executed cleanly inside PushIsolation without double-blending red).
    const BAND_WGSL: &str = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    if (in.uv.x < 0.5) {
        return vec4<f32>(200.0 / 255.0, 0.0, 0.0, 1.0);
    }
    return vec4<f32>(0.0, 200.0 / 255.0, 0.0, 1.0);
}
"#;

    let shader_rstb =
        compile_hook_shader_asset(BAND_WGSL, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
            .expect("compile band.wgsl");

    autoreleasepool(|_| {
        let renderer = renderer(ARTBOARD_SIZE, ARTBOARD_SIZE);
        let mut file = ptr::null_mut();
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_file_new_empty_metal(
                    renderer,
                    ARTBOARD_SIZE as f32,
                    ARTBOARD_SIZE as f32,
                    &raw mut file,
                    &raw mut result,
                )
            },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };

        let name = "shaders/band.wgsl";
        let name_view = NuxStringView {
            data: name.as_ptr().cast(),
            len: name.len(),
        };
        assert_eq!(
            unsafe {
                nux_file_register_shader_with_trusted_native_shaders(
                    file,
                    name_view,
                    shader_rstb.as_ptr(),
                    shader_rstb.len(),
                )
            },
            NuxStatus::Ok
        );

        let mut artboard = ptr::null_mut();
        let mut player = ptr::null_mut();
        assert_eq!(
            unsafe { nux_artboard_instance_new(file, 0, &raw mut artboard) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { nux_player_new_static(artboard, &raw mut player) },
            NuxStatus::Ok
        );

        let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b.create(1, LAYOUT_COMPONENT, Some(WireObjectRef::Loaded(0)), None)
            .set_number(WireObjectRef::Id(1), PROP_OPACITY, 0.5)
            .create(2, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(1)), None)
            .set_unsigned(WireObjectRef::Id(2), DISPLAY, 1)
            .set_unsigned(WireObjectRef::Id(2), WIDTH_KIND, 1)
            .set_number(WireObjectRef::Id(2), WIDTH_KIND + 1, ARTBOARD_SIZE as f32)
            .set_unsigned(WireObjectRef::Id(2), HEIGHT_KIND, 1)
            .set_number(WireObjectRef::Id(2), HEIGHT_KIND + 1, ARTBOARD_SIZE as f32)
            .create(3, FILL, Some(WireObjectRef::Id(1)), None)
            .create(4, SOLID_COLOR, Some(WireObjectRef::Id(3)), None)
            .set_color(WireObjectRef::Id(4), SOLID_COLOR_VALUE, 0xFFC8_0000)
            // Partial-height ShaderDrawable covering y in [20..44] over the red fill.
            .create(10, LAYOUT_COMPONENT, Some(WireObjectRef::Id(1)), None)
            .create(11, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(10)), None)
            .set_unsigned(WireObjectRef::Id(11), DISPLAY, 1)
            .set_unsigned(WireObjectRef::Id(11), POSITION, 1) // Absolute
            .set_unsigned(WireObjectRef::Id(11), INSET_TOP_KIND, 1)
            .set_number(WireObjectRef::Id(11), INSET_TOP_KIND + 1, 20.0)
            .set_unsigned(WireObjectRef::Id(11), WIDTH_KIND, 1)
            .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, ARTBOARD_SIZE as f32)
            .set_unsigned(WireObjectRef::Id(11), HEIGHT_KIND, 1)
            .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, 24.0)
            .create(12, TYPE_SHADER_DRAWABLE, Some(WireObjectRef::Id(10)), None)
            .set_asset(
                WireObjectRef::Id(12),
                PROP_SHADER_DRAWABLE_ASSET_ID,
                "shaders/band.wgsl",
            );
        apply_nxcb_batch(player, b.finish());

        // Clear to opaque white (0xFFFF_FFFF):
        // - Outside shader (16, 10): 0.5 * (200, 0, 0) + 0.5 * (255, 255, 255) = RGB(228, 128, 128)
        // - Left inside shader (16, 32): identical RGB(228, 128, 128) (ZERO seam!)
        //   (without group isolation, double-compositing drops this to RGB(214, 64, 64)!)
        // - Right inside shader (48, 32): 0.5 * (0, 200, 0) + 0.5 * (255, 255, 255) = RGB(128, 228, 128)
        let (pixels, stride) =
            render_and_readback_bgra(renderer, player, ARTBOARD_SIZE, 0xFFFF_FFFF);
        let px = |x: usize, y: usize| -> [u8; 4] {
            let o = y * stride + x * 4;
            [pixels[o], pixels[o + 1], pixels[o + 2], pixels[o + 3]]
        };
        let above = px(16, 10);
        let left_in = px(16, 32);
        let right_in = px(48, 32);

        for c in 0..4 {
            assert!(
                above[c].abs_diff(left_in[c]) <= 1,
                "zero edge discontinuity across shader boundary on left half: above={above:?}, inside={left_in:?}"
            );
        }
        // BGRA8Unorm order: [B, G, R, A]
        assert!(
            left_in[0].abs_diff(128) <= 2
                && left_in[1].abs_diff(128) <= 2
                && left_in[2].abs_diff(228) <= 2,
            "isolated left shader band must blend once over white, got BGRA={left_in:?}"
        );
        assert!(
            right_in[0].abs_diff(128) <= 2
                && right_in[1].abs_diff(228) <= 2
                && right_in[2].abs_diff(128) <= 2,
            "isolated right green shader must render cleanly without double-blending red behind it, got BGRA={right_in:?}"
        );

        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { nux_artboard_instance_free(artboard) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
    });
}

#[test]
fn uncollapsing_display_none_child_in_translated_ancestor_renders_in_place_on_metal() {
    use runtime_test_support::nxcb_wire::{WireCommandBuffer, WireObjectRef};

    const LAYOUT_COMPONENT: u16 = 409;
    const LAYOUT_CSS_STYLE: u16 = 61000;
    const DISPLAY: u16 = 61000;
    const WIDTH_KIND: u16 = 61021;
    const HEIGHT_KIND: u16 = 61024;
    const NODE_X: u16 = 13;
    const NODE_Y: u16 = 14;
    const FILL: u16 = 20;
    const SOLID_COLOR: u16 = 18;
    const SOLID_COLOR_VALUE: u16 = 37;

    autoreleasepool(|_| {
        let renderer = renderer(ARTBOARD_SIZE, ARTBOARD_SIZE);
        let player = player_retaining_released_empty_owners(
            renderer,
            ARTBOARD_SIZE as f32,
            ARTBOARD_SIZE as f32,
        );

        // Frame 0: ancestor translated to (24, 20), child starts DISPLAY_NONE at local (0, 0).
        let mut b0 = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b0.create(1, LAYOUT_COMPONENT, Some(WireObjectRef::Loaded(0)), None)
            .set_number(WireObjectRef::Id(1), NODE_X, 24.0)
            .set_number(WireObjectRef::Id(1), NODE_Y, 20.0)
            .create(2, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(1)), None)
            .set_unsigned(WireObjectRef::Id(2), DISPLAY, 1)
            .set_unsigned(WireObjectRef::Id(2), WIDTH_KIND, 1)
            .set_number(WireObjectRef::Id(2), WIDTH_KIND + 1, 32.0)
            .set_unsigned(WireObjectRef::Id(2), HEIGHT_KIND, 1)
            .set_number(WireObjectRef::Id(2), HEIGHT_KIND + 1, 24.0)
            .create(10, LAYOUT_COMPONENT, Some(WireObjectRef::Id(1)), None)
            .create(11, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(10)), None)
            .set_unsigned(WireObjectRef::Id(11), DISPLAY, 3) // None
            .set_unsigned(WireObjectRef::Id(11), WIDTH_KIND, 1)
            .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, 32.0)
            .set_unsigned(WireObjectRef::Id(11), HEIGHT_KIND, 1)
            .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, 24.0)
            .create(12, FILL, Some(WireObjectRef::Id(10)), None)
            .create(13, SOLID_COLOR, Some(WireObjectRef::Id(12)), None)
            .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, FILL_ARGB);
        apply_nxcb_batch(player, b0.finish());

        let (p0, s0) = render_and_readback_bgra(renderer, player, ARTBOARD_SIZE, 0xFF00_0000);
        let px0 = |x: usize, y: usize| -> [u8; 4] {
            let o = y * s0 + x * 4;
            [p0[o], p0[o + 1], p0[o + 2], p0[o + 3]]
        };
        assert_eq!(px0(40, 32), [0x00, 0x00, 0x00, 0xff]);
        assert_eq!(px0(8, 8), [0x00, 0x00, 0x00, 0xff]);

        // Frame 1: un-collapse child to DISPLAY_FLEX; must render at (24..56, 20..44), NOT (0..32, 0..24).
        let mut b1 = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b1.set_unsigned(WireObjectRef::Id(11), DISPLAY, 1); // Flex
        apply_nxcb_batch(player, b1.finish());

        let (p1, s1) = render_and_readback_bgra(renderer, player, ARTBOARD_SIZE, 0xFF00_0000);
        let px1 = |x: usize, y: usize| -> [u8; 4] {
            let o = y * s1 + x * 4;
            [p1[o], p1[o + 1], p1[o + 2], p1[o + 3]]
        };
        assert_eq!(
            px1(40, 32),
            [0x40, 0xc0, 0x20, 0xff],
            "un-collapsed child must paint at translated ancestor coordinates (40, 32)"
        );
        assert_eq!(
            px1(8, 8),
            [0x00, 0x00, 0x00, 0xff],
            "un-collapsed child must NOT remain stuck at Mat2D::IDENTITY origin (8, 8)"
        );

        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
    });
}

const DPR_CANVAS_LUAU: &str = r#"
return function(factory_ctx)
    local ctx = factory_ctx
    local lastW, lastH = factory_ctx:size()
    return {
        init = function(self, context)
            ctx = context
            local w, h = context:size()
            lastW, lastH = w, h
            context:emit("dpr_init", context:pixelRatio())
            return true
        end,
        resize = function(self, size)
            lastW, lastH = size.x, size.y
            if ctx ~= nil then
                ctx:emit("dpr_resize", ctx:pixelRatio())
            end
        end,
        draw = function(self, renderer)
            local dpr = ctx and ctx:pixelRatio() or 1
            local p = Path.new()
            p:moveTo(Vector.xy(0, 0))
            p:lineTo(Vector.xy(lastW, 0))
            p:lineTo(Vector.xy(lastW, lastH))
            p:lineTo(Vector.xy(0, lastH))
            p:close()
            local color = if dpr >= 2.5 then Color.rgb(0, 200, 0) else Color.rgb(200, 0, 0)
            local paint = Paint.with({ style = "fill", color = color })
            renderer:drawPath(p, paint)
        end,
    }
end
"#;

fn compile_enveloped_luau(source: &str) -> Vec<u8> {
    nux_luau_common::set_all_flags(true);
    let bytecode = nux_luau_compiler::compile_source(source, &Default::default())
        .expect("compile canvas luau");
    let mut enveloped = Vec::with_capacity(1 + bytecode.len());
    enveloped.push(0u8);
    enveloped.extend_from_slice(&bytecode);
    enveloped
}

fn step_with_number_events(
    player: *mut NuxPlayer,
) -> (NuxPlayerSchedulingInfo, Vec<(String, f32)>) {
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
                unsafe { nux_player_step_result_event_property(step_result, i, 0, &raw mut prop) },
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

fn apply_nxcb_batch_with_events(
    player: *mut NuxPlayer,
    bytes: Vec<u8>,
) -> (NuxPlayerSchedulingInfo, Vec<(String, f32)>) {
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
    assert_eq!(
        unsafe { nux_player_driver_set(player, &driver) },
        NuxStatus::Ok
    );
    let result = step_with_number_events(player);
    assert_eq!(unsafe { nux_player_driver_clear(player) }, NuxStatus::Ok);
    assert!(state.applied);
    result
}

fn render_layout_scale_readback(
    renderer_handle: *mut NuxRenderer,
    player_handle: *mut NuxPlayer,
    pixel_size: u32,
    scale: f32,
) -> (Vec<u8>, usize) {
    let surface = readable_layer(renderer_handle, pixel_size, pixel_size);
    let drawable = surface
        .nextDrawable()
        .expect("live Metal drawable for high-DPI layout render");
    let device = surface.device().expect("Metal device");
    let stride = ((pixel_size as usize * 4) + 255) & !255;
    let length = stride * pixel_size as usize;
    let buffer = device
        .newBufferWithLength_options(length, MTLResourceOptions::StorageModeShared)
        .expect("shared readback buffer");
    let mut req = operation(
        NUX_METAL_DRAWABLE_STATE_AVAILABLE,
        Retained::as_ptr(&drawable).cast_mut().cast(),
    );
    req.clear_color = 0xFF00_0000;
    req.fit = NUX_RENDERER_FIT_LAYOUT;
    req.layout_scale_factor = scale;
    req.readback_buffer = Retained::as_ptr(&buffer).cast_mut().cast();
    req.readback_bytes_per_row = stride;
    let outcome = unsafe { render(renderer_handle, player_handle, req, NuxStatus::Ok) };
    assert_eq!(outcome.disposition, NUX_RENDERER_DISPOSITION_PRESENTED);
    let pixels =
        unsafe { std::slice::from_raw_parts(buffer.contents().as_ptr().cast::<u8>(), length) }
            .to_vec();
    (pixels, stride)
}

fn build_canvas_input_scroll_batch(script_name: &str) -> Vec<u8> {
    use nux::engine::{
        NxcbBuilder, ObjectRef,
        input::TYPE_TEXT_INPUT,
        scene::TYPE_LAYOUT_COMPONENT,
        scene3d::{PROP_SCENE3D_EVENT_PAYLOAD_KIND, TYPE_SCENE3D_EVENT_SLOT},
        script::{PROP_COMPONENT_NAME, PROP_SCRIPTED_DRAWABLE_ASSET_ID, TYPE_SCRIPTED_DRAWABLE},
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
        .set_number(ObjectRef::Id(2), WIDTH_KIND + 1, ARTBOARD_SIZE as f32)
        .set_unsigned(ObjectRef::Id(2), HEIGHT_KIND, 1)
        .set_number(ObjectRef::Id(2), HEIGHT_KIND + 1, ARTBOARD_SIZE as f32)
        .set_unsigned(ObjectRef::Id(2), OVERFLOW_Y, 3)
        .create(3, TYPE_SCROLL_CONSTRAINT, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(3), PROP_DRAG_DIRECTION, 1)
        // Child 1: <canvas> box (64x32)
        .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
        .create(11, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(10)), None)
        .set_unsigned(ObjectRef::Id(11), DISPLAY, 1)
        .set_unsigned(ObjectRef::Id(11), WIDTH_KIND, 1)
        .set_number(ObjectRef::Id(11), WIDTH_KIND + 1, ARTBOARD_SIZE as f32)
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
        // Child 2: <input> box (64x32) with SemanticData
        .create(
            20,
            TYPE_LAYOUT_COMPONENT,
            Some(ObjectRef::Id(1)),
            Some(ObjectRef::Id(10)),
        )
        .create(21, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(20)), None)
        .set_unsigned(ObjectRef::Id(21), DISPLAY, 1)
        .set_unsigned(ObjectRef::Id(21), WIDTH_KIND, 1)
        .set_number(ObjectRef::Id(21), WIDTH_KIND + 1, ARTBOARD_SIZE as f32)
        .set_unsigned(ObjectRef::Id(21), HEIGHT_KIND, 1)
        .set_number(ObjectRef::Id(21), HEIGHT_KIND + 1, 32.0)
        .set_number(ObjectRef::Id(21), FLEX_SHRINK, 0.0)
        .create(22, TYPE_TEXT_INPUT, Some(ObjectRef::Id(20)), None)
        .create(23, TYPE_SEMANTIC_DATA, Some(ObjectRef::Id(20)), None)
        .set_unsigned(ObjectRef::Id(23), PROP_SEMANTIC_ROLE, 11)
        .set_text(ObjectRef::Id(23), PROP_SEMANTIC_LABEL, "question")
        // Child 3: overflow spacer (64x128) so vertical scroll range > 0
        .create(
            30,
            TYPE_LAYOUT_COMPONENT,
            Some(ObjectRef::Id(1)),
            Some(ObjectRef::Id(20)),
        )
        .create(31, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(30)), None)
        .set_unsigned(ObjectRef::Id(31), DISPLAY, 1)
        .set_unsigned(ObjectRef::Id(31), WIDTH_KIND, 1)
        .set_number(ObjectRef::Id(31), WIDTH_KIND + 1, ARTBOARD_SIZE as f32)
        .set_unsigned(ObjectRef::Id(31), HEIGHT_KIND, 1)
        .set_number(ObjectRef::Id(31), HEIGHT_KIND + 1, 128.0)
        .set_number(ObjectRef::Id(31), FLEX_SHRINK, 0.0);
    b.finish()
}

fn assert_semantics_and_scroll_ok(player_handle: *mut NuxPlayer) {
    let mut snap = ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_semantic_snapshot(player_handle, &raw mut snap) },
        NuxStatus::Ok,
        "semantic snapshot immediately after PRESENTED must never return HandleMismatch"
    );
    assert_eq!(
        unsafe { nux_player_validate_semantic_snapshot(player_handle, snap) },
        NuxStatus::Ok
    );
    let mut info = NuxSemanticSnapshotInfo {
        struct_size: std::mem::size_of::<NuxSemanticSnapshotInfo>() as u32,
        ..NuxSemanticSnapshotInfo::default()
    };
    assert_eq!(
        unsafe { nux_semantic_snapshot_info(snap, &raw mut info) },
        NuxStatus::Ok
    );
    assert!(
        info.node_count >= 1,
        "expected semantic node for mounted <input>, got {}",
        info.node_count
    );
    assert!(
        info.scroll_region_count >= 1,
        "expected scroll region for mounted <scroll>, got {}",
        info.scroll_region_count
    );
    let mut region = NuxScrollRegionView {
        struct_size: std::mem::size_of::<NuxScrollRegionView>() as u32,
        ..NuxScrollRegionView::default()
    };
    assert_eq!(
        unsafe { nux_semantic_snapshot_scroll_region(snap, 0, &raw mut region) },
        NuxStatus::Ok
    );
    assert!(
        region.range_y > 0.0,
        "scroll region must report positive vertical range"
    );
    assert_eq!(unsafe { nux_semantic_snapshot_free(snap) }, NuxStatus::Ok);
}

#[test]
fn frame0_high_dpi_metal_present_with_canvas_input_and_scroll_preserves_semantic_snapshot() {
    let script_bytes = compile_enveloped_luau(DPR_CANVAS_LUAU);

    autoreleasepool(|_| {
        let renderer = renderer(ARTBOARD_SIZE * 3, ARTBOARD_SIZE * 3);
        let mut file = ptr::null_mut();
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_file_new_empty_metal(
                    renderer,
                    ARTBOARD_SIZE as f32,
                    ARTBOARD_SIZE as f32,
                    &raw mut file,
                    &raw mut result,
                )
            },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };

        let script_name = "sound.luau";
        assert_eq!(
            unsafe {
                nux_file_register_script(
                    file,
                    NuxStringView {
                        data: script_name.as_ptr().cast(),
                        len: script_name.len(),
                    },
                    script_bytes.as_ptr(),
                    script_bytes.len(),
                )
            },
            NuxStatus::Ok
        );

        let mut artboard = ptr::null_mut();
        let mut player = ptr::null_mut();
        assert_eq!(
            unsafe { nux_artboard_instance_new(file, 0, &raw mut artboard) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { nux_player_new_default(artboard, &raw mut player) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { nux_player_enable_semantics(player) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe {
                nux_player_layout_size_set(player, ARTBOARD_SIZE as f32, ARTBOARD_SIZE as f32)
            },
            NuxStatus::Ok
        );

        // Intentionally omit nux_player_pixel_ratio_set before Frame 0 to reproduce the exact
        // Frame-0 DPR 1.0 -> 3.0 transition on Retina iOS.
        let (sched_f0, events_f0) =
            apply_nxcb_batch_with_events(player, build_canvas_input_scroll_batch(script_name));
        assert!(sched_f0.render_required);
        assert!(
            events_f0
                .iter()
                .any(|(name, v)| name == "dpr_init" && (*v - 1.0).abs() < 1e-3),
            "expected default DPR 1.0 on Frame-0 init, got {events_f0:?}"
        );

        // Frame 0: render at 3.0x scale; immediate semantic snapshot + scroll regions must be Ok.
        let (pixels_f0, stride_f0) =
            render_layout_scale_readback(renderer, player, ARTBOARD_SIZE * 3, 3.0);
        assert_semantics_and_scroll_ok(player);

        // Canvas draw() on Frame 0 must already observe context:pixelRatio() == 3.0 (green BGRA).
        let o0 = 48 * stride_f0 + 96 * 4;
        assert!(
            pixels_f0[o0 + 1] >= 190 && pixels_f0[o0 + 2] <= 10,
            "Frame-0 canvas draw() must observe pixelRatio=3.0 (green), got BGRA={:?}",
            &pixels_f0[o0..o0 + 4]
        );

        // Frame 1 step: pending DPR resize callback delivers pixelRatio == 3.0 cleanly.
        let (sched_f1, events_f1) = step_with_number_events(player);
        assert!(
            sched_f1.render_required,
            "follow-up step after DPR change must mark render_required"
        );
        assert!(
            events_f1
                .iter()
                .any(|(name, v)| name == "dpr_resize" && (*v - 3.0).abs() < 1e-3),
            "expected dpr_resize=3.0 on follow-up step, got {events_f1:?}"
        );
        let _ = render_layout_scale_readback(renderer, player, ARTBOARD_SIZE * 3, 3.0);
        assert_semantics_and_scroll_ok(player);

        // Mid-session live DPR switch (3.0 -> 2.0, e.g. macOS window moving between monitors).
        let mut resize_outcome = NuxRendererOutcome::default();
        let mut resize_result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_renderer_resize(
                    renderer,
                    ARTBOARD_SIZE * 2,
                    ARTBOARD_SIZE * 2,
                    &raw mut resize_outcome,
                    &raw mut resize_result,
                )
            },
            NuxStatus::Ok
        );
        unsafe { assert_result(resize_result, NuxStatus::Ok) };

        let _ = render_layout_scale_readback(renderer, player, ARTBOARD_SIZE * 2, 2.0);
        assert_semantics_and_scroll_ok(player);

        let (sched_f2, events_f2) = step_with_number_events(player);
        assert!(
            sched_f2.render_required,
            "step after live 3.0 -> 2.0 DPR switch must mark render_required"
        );
        assert!(
            events_f2
                .iter()
                .any(|(name, v)| name == "dpr_resize" && (*v - 2.0).abs() < 1e-3),
            "expected dpr_resize=2.0 on step after live DPR switch, got {events_f2:?}"
        );
        let _ = render_layout_scale_readback(renderer, player, ARTBOARD_SIZE * 2, 2.0);
        assert_semantics_and_scroll_ok(player);

        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { nux_artboard_instance_free(artboard) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
    });
}

#[test]
fn pixel_ratio_set_before_frame0_initializes_canvas_at_3x_and_supports_live_dpr_switch() {
    let script_bytes = compile_enveloped_luau(DPR_CANVAS_LUAU);

    autoreleasepool(|_| {
        let renderer = renderer(ARTBOARD_SIZE * 3, ARTBOARD_SIZE * 3);
        let mut file = ptr::null_mut();
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_file_new_empty_metal(
                    renderer,
                    ARTBOARD_SIZE as f32,
                    ARTBOARD_SIZE as f32,
                    &raw mut file,
                    &raw mut result,
                )
            },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };

        let script_name = "sound.luau";
        assert_eq!(
            unsafe {
                nux_file_register_script(
                    file,
                    NuxStringView {
                        data: script_name.as_ptr().cast(),
                        len: script_name.len(),
                    },
                    script_bytes.as_ptr(),
                    script_bytes.len(),
                )
            },
            NuxStatus::Ok
        );

        let mut artboard = ptr::null_mut();
        let mut player = ptr::null_mut();
        assert_eq!(
            unsafe { nux_artboard_instance_new(file, 0, &raw mut artboard) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { nux_player_new_default(artboard, &raw mut player) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { nux_player_enable_semantics(player) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe {
                nux_player_layout_size_set(player, ARTBOARD_SIZE as f32, ARTBOARD_SIZE as f32)
            },
            NuxStatus::Ok
        );
        // Set real 3.0x DPR BEFORE Frame-0 mount/step.
        assert_eq!(
            unsafe { nux_player_pixel_ratio_set(player, 3.0) },
            NuxStatus::Ok
        );

        let (sched0, events0) =
            apply_nxcb_batch_with_events(player, build_canvas_input_scroll_batch(script_name));
        assert!(sched0.render_required);
        assert!(
            events0
                .iter()
                .any(|(name, v)| name == "dpr_init" && (*v - 3.0).abs() < 1e-3),
            "canvas init must observe pixelRatio=3.0 on Frame 0 when set upfront, got {events0:?}"
        );

        // Render Frame 0 at 3.0x: green fill, immediate semantics Ok, and zero Frame-1 resize churn.
        let (pixels0, stride0) =
            render_layout_scale_readback(renderer, player, ARTBOARD_SIZE * 3, 3.0);
        let o0 = 48 * stride0 + 96 * 4;
        assert!(
            pixels0[o0 + 1] >= 190 && pixels0[o0 + 2] <= 10,
            "Frame-0 canvas at 3.0x must paint green, got BGRA={:?}",
            &pixels0[o0..o0 + 4]
        );
        assert_semantics_and_scroll_ok(player);

        let (sched1, events1) = step_with_number_events(player);
        assert!(
            !sched1.render_required && events1.is_empty(),
            "zero wasted resize/render churn on Frame 1 when DPR was set upfront: sched={sched1:?}, events={events1:?}"
        );

        // Live DPR switch via nux_player_pixel_ratio_set(2.0) + step(0) + render(2.0x).
        assert_eq!(
            unsafe { nux_player_pixel_ratio_set(player, 2.0) },
            NuxStatus::Ok
        );
        let (sched2, events2) = step_with_number_events(player);
        assert!(sched2.render_required);
        assert!(
            events2
                .iter()
                .any(|(name, v)| name == "dpr_resize" && (*v - 2.0).abs() < 1e-3),
            "expected dpr_resize=2.0 after nux_player_pixel_ratio_set(2.0), got {events2:?}"
        );

        let mut resize_outcome = NuxRendererOutcome::default();
        let mut resize_result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_renderer_resize(
                    renderer,
                    ARTBOARD_SIZE * 2,
                    ARTBOARD_SIZE * 2,
                    &raw mut resize_outcome,
                    &raw mut resize_result,
                )
            },
            NuxStatus::Ok
        );
        unsafe { assert_result(resize_result, NuxStatus::Ok) };

        let (pixels2, stride2) =
            render_layout_scale_readback(renderer, player, ARTBOARD_SIZE * 2, 2.0);
        let o2 = 32 * stride2 + 64 * 4;
        assert!(
            pixels2[o2 + 2] >= 190 && pixels2[o2 + 1] <= 10,
            "2.0x render after DPR switch must paint red (dpr < 2.5), got BGRA={:?}",
            &pixels2[o2..o2 + 4]
        );
        assert_semantics_and_scroll_ok(player);

        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { nux_artboard_instance_free(artboard) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
    });
}
