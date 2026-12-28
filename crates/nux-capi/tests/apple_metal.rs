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

#[cfg(feature = "apple-authored-msl")]
#[test]
fn hoisted_independent_shaders_and_dependent_effects_preserve_exact_pixels_on_metal() {
    use primer_folder::{ShaderGeometryKind, ShaderHookKind, compile_hook_shader_asset};
    use runtime_test_support::nxcb_wire::{WireCommandBuffer, WireObjectRef};

    const LAYOUT_COMPONENT: u16 = 409;
    const LAYOUT_CSS_STYLE: u16 = 61000;
    const DISPLAY: u16 = 61000;
    const POSITION: u16 = 61002;
    const OVERFLOW_X: u16 = 61003;
    const OVERFLOW_Y: u16 = 61004;
    const WIDTH_KIND: u16 = 61021;
    const HEIGHT_KIND: u16 = 61024;
    const INSET_TOP_KIND: u16 = 61051;
    const INSET_LEFT_KIND: u16 = 61060;
    const PROP_OPACITY: u16 = 18;
    const FILL: u16 = 20;
    const SOLID_COLOR: u16 = 18;
    const SOLID_COLOR_VALUE: u16 = 37;
    const TYPE_BOX_FILTER: u16 = 61006;
    const PROP_BACKDROP_BLUR: u16 = 61132;
    const TYPE_SHADER_DRAWABLE: u16 = 63000;
    const PROP_SHADER_DRAWABLE_ASSET_ID: u16 = 63000;
    const TYPE_SHADER_EFFECT: u16 = 63001;
    const PROP_SHADER_EFFECT_ASSET_ID: u16 = 63010;

    const RED_WGSL: &str = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(200.0 / 255.0, 0.0, 0.0, 1.0);
}
"#;
    const BLUE_WGSL: &str = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 200.0 / 255.0, 1.0);
}
"#;
    // Dependent ShaderEffect reading `nux_layer`: inverts RGB channels while keeping alpha.
    const INVERT_EFFECT_WGSL: &str = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let c = textureSample(nux_layer, nux_sampler, in.uv);
    return vec4<f32>((1.0 - c.rgb) * c.a, c.a);
}
"#;

    let red_rstb =
        compile_hook_shader_asset(RED_WGSL, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
            .expect("compile red.wgsl");
    let blue_rstb =
        compile_hook_shader_asset(BLUE_WGSL, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
            .expect("compile blue.wgsl");
    let invert_rstb = compile_hook_shader_asset(
        INVERT_EFFECT_WGSL,
        ShaderHookKind::LayerEffect,
        ShaderGeometryKind::Quad,
    )
    .expect("compile invert.wgsl");

    const SIZE: u32 = 128;
    autoreleasepool(|_| {
        let renderer = renderer(SIZE, SIZE);
        let mut file = ptr::null_mut();
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_file_new_empty_metal(
                    renderer,
                    SIZE as f32,
                    SIZE as f32,
                    &raw mut file,
                    &raw mut result,
                )
            },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };

        for (name, bytes) in [
            ("shaders/red.wgsl", &red_rstb),
            ("shaders/blue.wgsl", &blue_rstb),
            ("shaders/invert.wgsl", &invert_rstb),
        ] {
            let view = NuxStringView {
                data: name.as_ptr().cast(),
                len: name.len(),
            };
            assert_eq!(
                unsafe {
                    nux_file_register_shader_with_trusted_native_shaders(
                        file,
                        view,
                        bytes.as_ptr(),
                        bytes.len(),
                    )
                },
                NuxStatus::Ok
            );
        }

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
        // 1. Opaque white background covering full 128x128 viewport (forces SceneTex background).
        b.create(1, LAYOUT_COMPONENT, Some(WireObjectRef::Loaded(0)), None)
            .create(2, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(1)), None)
            .set_unsigned(WireObjectRef::Id(2), DISPLAY, 1)
            .set_unsigned(WireObjectRef::Id(2), WIDTH_KIND, 1)
            .set_number(WireObjectRef::Id(2), WIDTH_KIND + 1, SIZE as f32)
            .set_unsigned(WireObjectRef::Id(2), HEIGHT_KIND, 1)
            .set_number(WireObjectRef::Id(2), HEIGHT_KIND + 1, SIZE as f32)
            .create(3, FILL, Some(WireObjectRef::Id(1)), None)
            .create(4, SOLID_COLOR, Some(WireObjectRef::Id(3)), None)
            .set_color(WireObjectRef::Id(4), SOLID_COLOR_VALUE, 0xFFFF_FFFF);

        // 2. Top half (y in [0..64]): `PushShaderEffect(invert.wgsl)` wrapping an overflow-hidden
        //    clip box (`x in [0..96]`) containing:
        //    - Independent red shader (`x in [0..56]`)
        //    - Overlapping vector green bar (`x in [32..80]`) -> MUST paint OVER red shader
        //    - Independent blue shader (`x in [64..120]`) -> MUST paint OVER green bar AND clip at x=96!
        b.create(
            10,
            LAYOUT_COMPONENT,
            Some(WireObjectRef::Loaded(0)),
            Some(WireObjectRef::Id(1)),
        )
        .create(11, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(10)), None)
        .set_unsigned(WireObjectRef::Id(11), DISPLAY, 1)
        .set_unsigned(WireObjectRef::Id(11), POSITION, 2)
        .set_unsigned(WireObjectRef::Id(11), INSET_TOP_KIND, 1)
        .set_number(WireObjectRef::Id(11), INSET_TOP_KIND + 1, 0.0)
        .set_unsigned(WireObjectRef::Id(11), INSET_LEFT_KIND, 1)
        .set_number(WireObjectRef::Id(11), INSET_LEFT_KIND + 1, 0.0)
        .set_unsigned(WireObjectRef::Id(11), WIDTH_KIND, 1)
        .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, 96.0)
        .set_unsigned(WireObjectRef::Id(11), HEIGHT_KIND, 1)
        .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, 64.0)
        .set_unsigned(WireObjectRef::Id(11), OVERFLOW_X, 2)
        .set_unsigned(WireObjectRef::Id(11), OVERFLOW_Y, 2)
        .create(12, TYPE_SHADER_EFFECT, Some(WireObjectRef::Id(10)), None)
        .set_asset(
            WireObjectRef::Id(12),
            PROP_SHADER_EFFECT_ASSET_ID,
            "shaders/invert.wgsl",
        )
        // Child 2a: red shader [0..56]
        .create(20, LAYOUT_COMPONENT, Some(WireObjectRef::Id(10)), None)
        .create(21, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(20)), None)
        .set_unsigned(WireObjectRef::Id(21), DISPLAY, 1)
        .set_unsigned(WireObjectRef::Id(21), POSITION, 2)
        .set_unsigned(WireObjectRef::Id(21), INSET_LEFT_KIND, 1)
        .set_number(WireObjectRef::Id(21), INSET_LEFT_KIND + 1, 0.0)
        .set_unsigned(WireObjectRef::Id(21), INSET_TOP_KIND, 1)
        .set_number(WireObjectRef::Id(21), INSET_TOP_KIND + 1, 0.0)
        .set_unsigned(WireObjectRef::Id(21), WIDTH_KIND, 1)
        .set_number(WireObjectRef::Id(21), WIDTH_KIND + 1, 56.0)
        .set_unsigned(WireObjectRef::Id(21), HEIGHT_KIND, 1)
        .set_number(WireObjectRef::Id(21), HEIGHT_KIND + 1, 64.0)
        .create(22, TYPE_SHADER_DRAWABLE, Some(WireObjectRef::Id(20)), None)
        .set_asset(
            WireObjectRef::Id(22),
            PROP_SHADER_DRAWABLE_ASSET_ID,
            "shaders/red.wgsl",
        )
        // Child 2b: vector green bar [32..80]
        .create(
            30,
            LAYOUT_COMPONENT,
            Some(WireObjectRef::Id(10)),
            Some(WireObjectRef::Id(20)),
        )
        .create(31, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(30)), None)
        .set_unsigned(WireObjectRef::Id(31), DISPLAY, 1)
        .set_unsigned(WireObjectRef::Id(31), POSITION, 2)
        .set_unsigned(WireObjectRef::Id(31), INSET_LEFT_KIND, 1)
        .set_number(WireObjectRef::Id(31), INSET_LEFT_KIND + 1, 32.0)
        .set_unsigned(WireObjectRef::Id(31), INSET_TOP_KIND, 1)
        .set_number(WireObjectRef::Id(31), INSET_TOP_KIND + 1, 0.0)
        .set_unsigned(WireObjectRef::Id(31), WIDTH_KIND, 1)
        .set_number(WireObjectRef::Id(31), WIDTH_KIND + 1, 48.0)
        .set_unsigned(WireObjectRef::Id(31), HEIGHT_KIND, 1)
        .set_number(WireObjectRef::Id(31), HEIGHT_KIND + 1, 64.0)
        .create(32, FILL, Some(WireObjectRef::Id(30)), None)
        .create(33, SOLID_COLOR, Some(WireObjectRef::Id(32)), None)
        .set_color(WireObjectRef::Id(33), SOLID_COLOR_VALUE, 0xFF00_C800)
        // Child 2c: blue shader [64..120] (extends past x=96 clip boundary!)
        .create(
            40,
            LAYOUT_COMPONENT,
            Some(WireObjectRef::Id(10)),
            Some(WireObjectRef::Id(30)),
        )
        .create(41, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(40)), None)
        .set_unsigned(WireObjectRef::Id(41), DISPLAY, 1)
        .set_unsigned(WireObjectRef::Id(41), POSITION, 2)
        .set_unsigned(WireObjectRef::Id(41), INSET_LEFT_KIND, 1)
        .set_number(WireObjectRef::Id(41), INSET_LEFT_KIND + 1, 64.0)
        .set_unsigned(WireObjectRef::Id(41), INSET_TOP_KIND, 1)
        .set_number(WireObjectRef::Id(41), INSET_TOP_KIND + 1, 0.0)
        .set_unsigned(WireObjectRef::Id(41), WIDTH_KIND, 1)
        .set_number(WireObjectRef::Id(41), WIDTH_KIND + 1, 56.0)
        .set_unsigned(WireObjectRef::Id(41), HEIGHT_KIND, 1)
        .set_number(WireObjectRef::Id(41), HEIGHT_KIND + 1, 64.0)
        .create(42, TYPE_SHADER_DRAWABLE, Some(WireObjectRef::Id(40)), None)
        .set_asset(
            WireObjectRef::Id(42),
            PROP_SHADER_DRAWABLE_ASSET_ID,
            "shaders/blue.wgsl",
        );

        // 3. Bottom-left (y in [64..128], x in [0..64]): `PushIsolation(opacity = 0.5)`
        //    containing TWO independent shaders (red + blue overlapping) -> must blend once over white!
        b.create(
            50,
            LAYOUT_COMPONENT,
            Some(WireObjectRef::Loaded(0)),
            Some(WireObjectRef::Id(10)),
        )
        .set_number(WireObjectRef::Id(50), PROP_OPACITY, 0.5)
        .create(51, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(50)), None)
        .set_unsigned(WireObjectRef::Id(51), DISPLAY, 1)
        .set_unsigned(WireObjectRef::Id(51), POSITION, 2)
        .set_unsigned(WireObjectRef::Id(51), INSET_LEFT_KIND, 1)
        .set_number(WireObjectRef::Id(51), INSET_LEFT_KIND + 1, 0.0)
        .set_unsigned(WireObjectRef::Id(51), INSET_TOP_KIND, 1)
        .set_number(WireObjectRef::Id(51), INSET_TOP_KIND + 1, 64.0)
        .set_unsigned(WireObjectRef::Id(51), WIDTH_KIND, 1)
        .set_number(WireObjectRef::Id(51), WIDTH_KIND + 1, 64.0)
        .set_unsigned(WireObjectRef::Id(51), HEIGHT_KIND, 1)
        .set_number(WireObjectRef::Id(51), HEIGHT_KIND + 1, 64.0)
        // First child: full red shader
        .create(52, LAYOUT_COMPONENT, Some(WireObjectRef::Id(50)), None)
        .create(53, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(52)), None)
        .set_unsigned(WireObjectRef::Id(53), DISPLAY, 1)
        .set_unsigned(WireObjectRef::Id(53), POSITION, 2)
        .set_unsigned(WireObjectRef::Id(53), WIDTH_KIND, 1)
        .set_number(WireObjectRef::Id(53), WIDTH_KIND + 1, 64.0)
        .set_unsigned(WireObjectRef::Id(53), HEIGHT_KIND, 1)
        .set_number(WireObjectRef::Id(53), HEIGHT_KIND + 1, 64.0)
        .create(54, TYPE_SHADER_DRAWABLE, Some(WireObjectRef::Id(52)), None)
        .set_asset(
            WireObjectRef::Id(54),
            PROP_SHADER_DRAWABLE_ASSET_ID,
            "shaders/red.wgsl",
        )
        // Second child: right half blue shader overlapping red
        .create(
            55,
            LAYOUT_COMPONENT,
            Some(WireObjectRef::Id(50)),
            Some(WireObjectRef::Id(52)),
        )
        .create(56, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(55)), None)
        .set_unsigned(WireObjectRef::Id(56), DISPLAY, 1)
        .set_unsigned(WireObjectRef::Id(56), POSITION, 2)
        .set_unsigned(WireObjectRef::Id(56), INSET_LEFT_KIND, 1)
        .set_number(WireObjectRef::Id(56), INSET_LEFT_KIND + 1, 32.0)
        .set_unsigned(WireObjectRef::Id(56), WIDTH_KIND, 1)
        .set_number(WireObjectRef::Id(56), WIDTH_KIND + 1, 32.0)
        .set_unsigned(WireObjectRef::Id(56), HEIGHT_KIND, 1)
        .set_number(WireObjectRef::Id(56), HEIGHT_KIND + 1, 64.0)
        .create(57, TYPE_SHADER_DRAWABLE, Some(WireObjectRef::Id(55)), None)
        .set_asset(
            WireObjectRef::Id(57),
            PROP_SHADER_DRAWABLE_ASSET_ID,
            "shaders/blue.wgsl",
        );

        // 4. Backdrop-filter pill (`blur(6px)`) straddling the boundary between inverted-red
        //    and inverted-green at (x in [24..40], y in [40..60]) -> promotes root to SceneTex!
        b.create(
            70,
            LAYOUT_COMPONENT,
            Some(WireObjectRef::Loaded(0)),
            Some(WireObjectRef::Id(50)),
        )
        .create(71, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(70)), None)
        .set_unsigned(WireObjectRef::Id(71), DISPLAY, 1)
        .set_unsigned(WireObjectRef::Id(71), POSITION, 2)
        .set_unsigned(WireObjectRef::Id(71), INSET_LEFT_KIND, 1)
        .set_number(WireObjectRef::Id(71), INSET_LEFT_KIND + 1, 24.0)
        .set_unsigned(WireObjectRef::Id(71), INSET_TOP_KIND, 1)
        .set_number(WireObjectRef::Id(71), INSET_TOP_KIND + 1, 40.0)
        .set_unsigned(WireObjectRef::Id(71), WIDTH_KIND, 1)
        .set_number(WireObjectRef::Id(71), WIDTH_KIND + 1, 16.0)
        .set_unsigned(WireObjectRef::Id(71), HEIGHT_KIND, 1)
        .set_number(WireObjectRef::Id(71), HEIGHT_KIND + 1, 20.0)
        .create(72, TYPE_BOX_FILTER, Some(WireObjectRef::Id(70)), None)
        .set_number(WireObjectRef::Id(72), PROP_BACKDROP_BLUR, 6.0);

        apply_nxcb_batch(player, b.finish());

        let (pixels, stride) = render_and_readback_bgra(renderer, player, SIZE, 0xFFFF_FFFF);
        let px = |x: usize, y: usize| -> [u8; 4] {
            let o = y * stride + x * 4;
            [pixels[o], pixels[o + 1], pixels[o + 2], pixels[o + 3]]
        };

        // BGRA order: [B, G, R, A]
        // Inside ShaderEffect (inverted):
        // - (16, 16): red (200,0,0) inverted -> RGB(55, 255, 255) => BGRA(255, 255, 55, 255)
        let inv_red = px(16, 16);
        assert!(
            inv_red[0].abs_diff(255) <= 2
                && inv_red[1].abs_diff(255) <= 2
                && inv_red[2].abs_diff(55) <= 2,
            "inverted red shader pixel mismatch: BGRA={inv_red:?}"
        );
        // - (48, 16): green vector over red shader (z-order!) -> inverted RGB(255, 55, 255) => BGRA(255, 55, 255, 255)
        let inv_green = px(48, 16);
        assert!(
            inv_green[0].abs_diff(255) <= 2
                && inv_green[1].abs_diff(55) <= 2
                && inv_green[2].abs_diff(255) <= 2,
            "inverted overlapping green vector pixel mismatch: BGRA={inv_green:?}"
        );
        // - (72, 16): interior of blue shader [64, 96) overlapping green bar [32, 80) (z-order!)
        //   -> inverted RGB(255, 255, 55) => BGRA(55, 255, 255, 255)
        let inv_blue_overlap = px(72, 16);
        assert!(
            inv_blue_overlap[0].abs_diff(55) <= 2
                && inv_blue_overlap[1].abs_diff(255) <= 2
                && inv_blue_overlap[2].abs_diff(255) <= 2,
            "inverted blue shader over green vector overlap pixel mismatch: BGRA={inv_blue_overlap:?}"
        );
        // - (84, 16): blue shader extending past green bar inside clip [64, 96) -> inverted blue
        let inv_blue = px(84, 16);
        assert!(
            inv_blue[0].abs_diff(55) <= 2
                && inv_blue[1].abs_diff(255) <= 2
                && inv_blue[2].abs_diff(255) <= 2,
            "inverted blue shader pixel mismatch: BGRA={inv_blue:?}"
        );
        // - (110, 16): past x=96 overflow-hidden clip -> MUST remain un-inverted white background!
        let clipped_out = px(110, 16);
        assert!(
            clipped_out[0] >= 253 && clipped_out[1] >= 253 && clipped_out[2] >= 253,
            "blue shader overflowing clip box must be clipped cleanly: BGRA={clipped_out:?}"
        );

        // Inside PushIsolation(opacity = 0.5) over white:
        // - (16, 96): red shader at 0.5 over white -> RGB(228, 128, 128) => BGRA(128, 128, 228)
        let iso_red = px(16, 96);
        assert!(
            iso_red[0].abs_diff(128) <= 2
                && iso_red[1].abs_diff(128) <= 2
                && iso_red[2].abs_diff(228) <= 2,
            "isolated hoisted red shader pixel mismatch: BGRA={iso_red:?}"
        );
        // - (48, 96): blue shader overlapping red at 0.5 over white (single blend, zero red leak!)
        //   -> RGB(128, 128, 228) => BGRA(228, 128, 128)
        let iso_blue = px(48, 96);
        assert!(
            iso_blue[0].abs_diff(228) <= 2
                && iso_blue[1].abs_diff(128) <= 2
                && iso_blue[2].abs_diff(128) <= 2,
            "isolated hoisted overlapping blue shader must not double-blend red: BGRA={iso_blue:?}"
        );

        // Inside backdrop-filter pill at seam (32, 50): blur mixes inverted-red RGB(55,255,255)
        // and inverted-green RGB(255,55,255) -> both R and G are intermediate (~120..190), B stays ~255!
        let glass = px(32, 50);
        assert!(
            glass[0] >= 245 && glass[1] > 90 && glass[1] < 220 && glass[2] > 90 && glass[2] < 220,
            "backdrop-filter over dependent ShaderEffect must sample blurred inverted seam: BGRA={glass:?}"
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

fn render_rect_layout_scale_readback(
    renderer_handle: *mut NuxRenderer,
    player_handle: *mut NuxPlayer,
    pixel_w: u32,
    pixel_h: u32,
    scale: f32,
) -> (Vec<u8>, usize) {
    let surface = readable_layer(renderer_handle, pixel_w, pixel_h);
    let drawable = surface
        .nextDrawable()
        .expect("live Metal drawable for rectangular layout render");
    let device = surface.device().expect("Metal device");
    let stride = ((pixel_w as usize * 4) + 255) & !255;
    let length = stride * pixel_h as usize;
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

fn build_fullscreen_scene3d_batch(
    script_name: &str,
    logical_w: f32,
    logical_h: f32,
    shadow_mode: u32,
) -> Vec<u8> {
    use nux::engine::{
        NxcbBuilder, ObjectRef,
        scene::TYPE_LAYOUT_COMPONENT,
        scene3d::{
            PROP_SCENE3D_EXPOSURE, PROP_SCENE3D_SCRIPT_ASSET_ID, PROP_SCENE3D_SHADOW_MODE,
            TYPE_SCENE3D,
        },
    };

    const LAYOUT_CSS_STYLE: u16 = 61000;
    const DISPLAY: u16 = 61000;
    const WIDTH_KIND: u16 = 61021;
    const HEIGHT_KIND: u16 = 61024;
    const ROOT: ObjectRef = ObjectRef::Loaded(0);

    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
        .create(2, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(2), DISPLAY, 1)
        .set_unsigned(ObjectRef::Id(2), WIDTH_KIND, 1)
        .set_number(ObjectRef::Id(2), WIDTH_KIND + 1, logical_w)
        .set_unsigned(ObjectRef::Id(2), HEIGHT_KIND, 1)
        .set_number(ObjectRef::Id(2), HEIGHT_KIND + 1, logical_h)
        .create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None)
        .set_asset(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, script_name)
        .set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SHADOW_MODE, shadow_mode)
        .set_number(ObjectRef::Id(3), PROP_SCENE3D_EXPOSURE, 1.2);
    b.finish()
}

const SCENE3D_PRO_MAX_MSAA_LUAU: &str = r#"
return function(scene)
    scene:setBackground(Color.rgb(0, 0, 0))
    scene.camera:setPosition(vector.create(0, 0, 3.2))
    scene.camera:lookAt(vector.create(0, 0, 0))
    scene:addLight({
        kind = "directional",
        direction = vector.create(0, 0, -1),
        color = Color.rgb(255, 255, 255),
        intensity = 3.5,
    })
    -- Four dense procedural meshes (~9.9 MiB total GPU vertex + index memory)
    -- parked behind the plate to simulate a large skinned mascot alongside the
    -- 1320x1554 target (where Private 4x MSAA targets alone would hit 70.43 MiB).
    for i = 1, 4 do
        local heavy = Mesh3D.plane(0.01, 0.01, 175, 175)
        scene:spawn(heavy, { position = vector.create(0, 0, -2.0 - i * 0.05) })
    end
    -- Thin flat plate rotated around Z so its front face has uniform brightness
    -- and diagonal silhouette edges reveal 4x MSAA partial-coverage pixels.
    scene:spawn(Mesh3D.box(1.8, 1.0, 0.02), {
        position = vector.create(0, 0, 0),
        euler = vector.create(0, 0, 0.35),
        tint = Color.rgb(255, 255, 255),
    })
    return {}
end
"#;

const SCENE3D_PRO_MAX_SHADOW_LUAU: &str = r#"
return function(scene)
    scene:setEnvironment("dark")
    scene:setToneMapping("linear")
    scene:setExposure(0.5)
    scene:setBackground(Color.rgb(0, 0, 0))
    scene.camera:setPosition(vector.create(0, 3.0, 4.2))
    scene.camera:lookAt(vector.create(0, -1.0, 0))
    scene:addLight({
        kind = "directional",
        direction = vector.create(-0.6, -1.0, 0.0),
        color = Color.rgb(255, 255, 255),
        intensity = 4.0,
        castShadow = true,
    })
    -- Flat white floor receiving the directional shadow.
    scene:spawn(Mesh3D.box(7.0, 0.1, 7.0), {
        position = vector.create(0, -1.0, 0),
        tint = Color.rgb(255, 255, 255),
        castShadow = false,
        receiveShadow = true,
    })
    -- Occluder positioned along the light ray so its shadow lands near the
    -- center of the floor (x ~ 0, z = 0) while leaving the right floor lit.
    scene:spawn(Mesh3D.box(1.1, 0.25, 1.4), {
        position = vector.create(0.9, 0.5, 0.0),
        tint = Color.rgb(255, 255, 255),
        castShadow = true,
        receiveShadow = false,
    })
    return {}
end
"#;

#[test]
fn scene3d_3x_iphone_pro_max_keeps_4x_msaa_and_directional_shadows_with_memoryless_targets() {
    // Exact 3x iPhone 17 Pro Max fullscreen <scene3d> dimensions (440x518 pt -> 1320x1554 px).
    // Without MTLStorageModeMemoryless, 4x MSAA Private targets alone consume 70.43 MiB > 64 MiB
    // and silently drop MSAA to 1x; with memoryless targets, resident target memory is only
    // 7.82 MiB (plus 8 MiB when directional shadows are active), keeping crisp 4x MSAA active.
    const LOGICAL_W: f32 = 440.0;
    const LOGICAL_H: f32 = 518.0;
    const SCALE: f32 = 3.0;
    const PIXEL_W: u32 = 1320;
    const PIXEL_H: u32 = 1554;

    let msaa_script = compile_enveloped_luau(SCENE3D_PRO_MAX_MSAA_LUAU);
    let shadow_script = compile_enveloped_luau(SCENE3D_PRO_MAX_SHADOW_LUAU);

    autoreleasepool(|_| {
        let renderer = renderer(PIXEL_W, PIXEL_H);
        let mut device_pointer = ptr::null_mut();
        let mut dev_result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_renderer_copy_metal_device(
                    renderer,
                    &raw mut device_pointer,
                    &raw mut dev_result,
                )
            },
            NuxStatus::Ok
        );
        unsafe { assert_result(dev_result, NuxStatus::Ok) };
        let device: Retained<ProtocolObject<dyn MTLDevice>> =
            unsafe { Retained::from_raw(device_pointer.cast()).expect("copied +1 MTLDevice") };
        let is_apple_tbdr = device.supportsFamily(objc2_metal::MTLGPUFamily::Apple1);

        let render_scene =
            |script_name: &str, script_bytes: &[u8], shadow_mode: u32| -> (Vec<u8>, usize) {
                let mut file = ptr::null_mut();
                let mut result = ptr::null_mut();
                assert_eq!(
                    unsafe {
                        nux_file_new_empty_metal(
                            renderer,
                            LOGICAL_W,
                            LOGICAL_H,
                            &raw mut file,
                            &raw mut result,
                        )
                    },
                    NuxStatus::Ok
                );
                unsafe { assert_result(result, NuxStatus::Ok) };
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
                    unsafe { nux_player_layout_size_set(player, LOGICAL_W, LOGICAL_H) },
                    NuxStatus::Ok
                );
                assert_eq!(
                    unsafe { nux_player_pixel_ratio_set(player, SCALE) },
                    NuxStatus::Ok
                );
                let (sched, _) = apply_nxcb_batch_with_events(
                    player,
                    build_fullscreen_scene3d_batch(script_name, LOGICAL_W, LOGICAL_H, shadow_mode),
                );
                assert!(sched.render_required);
                let out =
                    render_rect_layout_scale_readback(renderer, player, PIXEL_W, PIXEL_H, SCALE);
                assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
                assert_eq!(
                    unsafe { nux_artboard_instance_free(artboard) },
                    NuxStatus::Ok
                );
                assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
                out
            };

        // Part A: 1320x1554 rotated flat plate + ~10 MiB procedural meshes -> verify 4x MSAA
        // produces genuine sub-pixel anti-aliased edge coverage on Apple TBDR GPUs.
        let (pixels, stride) = render_scene("msaa_promax.luau", &msaa_script, 0);
        let luma = |x: usize, y: usize| -> u32 {
            let o = y * stride + x * 4;
            (u32::from(pixels[o]) + u32::from(pixels[o + 1]) + u32::from(pixels[o + 2])) / 3
        };
        let center_luma = luma(PIXEL_W as usize / 2, PIXEL_H as usize / 2);
        let corner_luma = luma(16, 16);
        assert!(
            center_luma >= 150,
            "expected bright plate center at 1320x1554, got luma={center_luma}"
        );
        assert!(
            corner_luma <= 5,
            "expected pure black background corner, got luma={corner_luma}"
        );

        let mut aa_edge_pixels = 0usize;
        let low_thresh = 15;
        let high_thresh = center_luma.saturating_sub(25);
        for y in 2..(PIXEL_H as usize - 2) {
            for x in 2..(PIXEL_W as usize - 2) {
                let c = luma(x, y);
                if c > low_thresh && c < high_thresh {
                    let neighbors = [
                        luma(x - 1, y),
                        luma(x + 1, y),
                        luma(x, y - 1),
                        luma(x, y + 1),
                    ];
                    let touches_bg = neighbors.iter().any(|&n| n <= 8);
                    let touches_fg = neighbors.iter().any(|&n| n >= high_thresh);
                    if touches_bg && touches_fg {
                        aa_edge_pixels += 1;
                    }
                }
            }
        }
        if is_apple_tbdr {
            assert!(
                aa_edge_pixels >= 100,
                "expected 4x MSAA anti-aliased silhouette edge pixels at 1320x1554 on Apple TBDR, got only {aa_edge_pixels} (center_luma={center_luma})"
            );
        }

        // Part B: Directional shadow-casting scene at 1320x1554 (shadow_mode = 2 vs 0).
        // Verifies shadow map stays resident Private and casts real shadows while main
        // 4x MSAA color + depth targets are Memoryless.
        let (unshadowed_px, unshadowed_stride) =
            render_scene("shadow_promax_off.luau", &shadow_script, 0);
        let (shadow_px, shadow_stride) =
            render_scene("shadow_promax_on.luau", &shadow_script, 2);
        let px_luma = |buf: &[u8], st: usize, x: usize, y: usize| -> u32 {
            let o = y * st + x * 4;
            (u32::from(buf[o]) + u32::from(buf[o + 1]) + u32::from(buf[o + 2])) / 3
        };
        let row_y = PIXEL_H as usize / 2;
        let center_x = PIXEL_W as usize / 2;
        let center_unshadowed = px_luma(&unshadowed_px, unshadowed_stride, center_x, row_y);
        let center_shadowed = px_luma(&shadow_px, shadow_stride, center_x, row_y);
        let right_lit = px_luma(&shadow_px, shadow_stride, (PIXEL_W as usize * 3) / 4, row_y);
        assert!(
            center_unshadowed >= 150
                && right_lit >= 150
                && center_unshadowed.saturating_sub(center_shadowed) >= 40
                && right_lit.saturating_sub(center_shadowed) >= 40,
            "expected directional shadow to darken occluded center floor at 1320x1554, got center_unshadowed={center_unshadowed}, center_shadowed={center_shadowed}, right_lit={right_lit}"
        );

        assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
    });
}

#[cfg(feature = "apple-authored-msl")]
#[test]
fn bucketed_filter_backdrop_and_shader_effect_targets_prevent_bleed_and_match_exact_pixels_on_metal()
{
    use primer_folder::{ShaderGeometryKind, ShaderHookKind, compile_hook_shader_asset};
    use runtime_test_support::nxcb_wire::{WireCommandBuffer, WireObjectRef};

    const LAYOUT_COMPONENT: u16 = 409;
    const LAYOUT_CSS_STYLE: u16 = 61000;
    const DISPLAY: u16 = 61000;
    const POSITION: u16 = 61002;
    const WIDTH_KIND: u16 = 61021;
    const HEIGHT_KIND: u16 = 61024;
    const INSET_TOP_KIND: u16 = 61051;
    const INSET_LEFT_KIND: u16 = 61060;
    const FILL: u16 = 20;
    const SOLID_COLOR: u16 = 18;
    const SOLID_COLOR_VALUE: u16 = 37;
    const TYPE_BOX_FILTER: u16 = 61006;
    const PROP_FILTER_BLUR: u16 = 61120;
    const PROP_FILTER_SATURATE: u16 = 61123;
    const PROP_FILTER_DROP_SHADOW_OFFSET_X: u16 = 61128;
    const PROP_FILTER_DROP_SHADOW_OFFSET_Y: u16 = 61129;
    const PROP_FILTER_DROP_SHADOW_BLUR: u16 = 61130;
    const PROP_FILTER_DROP_SHADOW_COLOR: u16 = 61131;
    const PROP_BACKDROP_BLUR: u16 = 61132;
    const TYPE_SHADER_EFFECT: u16 = 63001;
    const PROP_SHADER_EFFECT_ASSET_ID: u16 = 63010;

    const INVERT_EFFECT_WGSL: &str = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let c = textureSample(nux_layer, nux_sampler, in.uv);
    return vec4<f32>((1.0 - c.rgb) * c.a, c.a);
}
"#;
    let invert_rstb = compile_hook_shader_asset(
        INVERT_EFFECT_WGSL,
        ShaderHookKind::LayerEffect,
        ShaderGeometryKind::Quad,
    )
    .expect("compile invert.wgsl");

    const CANVAS_W: u32 = 256;
    const CANVAS_H: u32 = 192;

    let max_pixel_diff =
        |a: &[u8], a_stride: usize, b: &[u8], b_stride: usize| -> (u8, usize, usize) {
            let mut max_d = 0u8;
            let mut max_x = 0usize;
            let mut max_y = 0usize;
            for y in 0..CANVAS_H as usize {
                for x in 0..CANVAS_W as usize {
                    let ao = y * a_stride + x * 4;
                    let bo = y * b_stride + x * 4;
                    for c in 0..4 {
                        let d = a[ao + c].abs_diff(b[bo + c]);
                        if d > max_d {
                            max_d = d;
                            max_x = x;
                            max_y = y;
                        }
                    }
                }
            }
            (max_d, max_x, max_y)
        };

    let make_player = |register_shader: bool| -> (
        *mut NuxRenderer,
        *mut NuxFile,
        *mut NuxArtboardInstance,
        *mut NuxPlayer,
    ) {
        let r = renderer(CANVAS_W, CANVAS_H);
        let mut file = ptr::null_mut();
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_file_new_empty_metal(
                    r,
                    CANVAS_W as f32,
                    CANVAS_H as f32,
                    &raw mut file,
                    &raw mut result,
                )
            },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };
        if register_shader {
            let name = "shaders/invert.wgsl";
            let view = NuxStringView {
                data: name.as_ptr().cast(),
                len: name.len(),
            };
            assert_eq!(
                unsafe {
                    nux_file_register_shader_with_trusted_native_shaders(
                        file,
                        view,
                        invert_rstb.as_ptr(),
                        invert_rstb.len(),
                    )
                },
                NuxStatus::Ok
            );
        }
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
        (r, file, artboard, player)
    };

    let free_player =
        |r: *mut NuxRenderer, file: *mut NuxFile, ab: *mut NuxArtboardInstance, p: *mut NuxPlayer| {
            assert_eq!(unsafe { nux_player_free(p) }, NuxStatus::Ok);
            assert_eq!(unsafe { nux_artboard_instance_free(ab) }, NuxStatus::Ok);
            assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
            assert_eq!(unsafe { nux_renderer_free(r) }, NuxStatus::Ok);
        };

    autoreleasepool(|_| {
        // --- Case 1: Element `filter="blur(2px)"` animating +1px/frame after oversized bright magenta frame ---
        let build_blur_scene = |w: f32, h: f32, color: u32| -> Vec<u8> {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            b.create(1, LAYOUT_COMPONENT, Some(WireObjectRef::Loaded(0)), None)
                .create(2, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(1)), None)
                .set_unsigned(WireObjectRef::Id(2), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(2), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(2), WIDTH_KIND + 1, CANVAS_W as f32)
                .set_unsigned(WireObjectRef::Id(2), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(2), HEIGHT_KIND + 1, CANVAS_H as f32)
                .create(3, FILL, Some(WireObjectRef::Id(1)), None)
                .create(4, SOLID_COLOR, Some(WireObjectRef::Id(3)), None)
                .set_color(WireObjectRef::Id(4), SOLID_COLOR_VALUE, 0xFF10_1010)
                .create(
                    10,
                    LAYOUT_COMPONENT,
                    Some(WireObjectRef::Loaded(0)),
                    Some(WireObjectRef::Id(1)),
                )
                .create(11, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(10)), None)
                .set_unsigned(WireObjectRef::Id(11), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(11), POSITION, 2)
                .set_unsigned(WireObjectRef::Id(11), INSET_LEFT_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_LEFT_KIND + 1, 20.0)
                .set_unsigned(WireObjectRef::Id(11), INSET_TOP_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_TOP_KIND + 1, 20.0)
                .set_unsigned(WireObjectRef::Id(11), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, w)
                .set_unsigned(WireObjectRef::Id(11), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, h)
                .create(12, FILL, Some(WireObjectRef::Id(10)), None)
                .create(13, SOLID_COLOR, Some(WireObjectRef::Id(12)), None)
                .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, color)
                .create(14, TYPE_BOX_FILTER, Some(WireObjectRef::Id(10)), None)
                .set_number(WireObjectRef::Id(14), PROP_FILTER_BLUR, 2.0);
            b.finish()
        };
        let (r_anim, f_anim, ab_anim, p_anim) = make_player(false);
        apply_nxcb_batch(p_anim, build_blur_scene(180.0, 120.0, 0xFFFF_00FF));
        let _ = render_rect_layout_scale_readback(r_anim, p_anim, CANVAS_W, CANVAS_H, 1.0);
        let mut blur_anim_px = Vec::new();
        let mut blur_anim_stride = 0usize;
        for step in 0..30u32 {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            b.set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, 100.0 + step as f32)
                .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, 90.0)
                .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, 0xFF00_DC00);
            apply_nxcb_batch(p_anim, b.finish());
            let (px, st) =
                render_rect_layout_scale_readback(r_anim, p_anim, CANVAS_W, CANVAS_H, 1.0);
            blur_anim_px = px;
            blur_anim_stride = st;
        }
        let (r_ref, f_ref, ab_ref, p_ref) = make_player(false);
        apply_nxcb_batch(p_ref, build_blur_scene(129.0, 90.0, 0xFF00_DC00));
        let (blur_ref_px, blur_ref_stride) =
            render_rect_layout_scale_readback(r_ref, p_ref, CANVAS_W, CANVAS_H, 1.0);
        let (diff, dx, dy) =
            max_pixel_diff(&blur_anim_px, blur_anim_stride, &blur_ref_px, blur_ref_stride);
        assert!(
            diff <= 1,
            "bucketed element blur(2px) diverged from exact cold render: max_diff={diff} at ({dx},{dy})"
        );
        free_player(r_anim, f_anim, ab_anim, p_anim);
        free_player(r_ref, f_ref, ab_ref, p_ref);

        // --- Case 2: Element `drop-shadow(-6px, -6px, 4px, #FF0000) saturate(1.2)` (negative offset!) ---
        let build_ds_scene = |w: f32, h: f32, color: u32| -> Vec<u8> {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            b.create(1, LAYOUT_COMPONENT, Some(WireObjectRef::Loaded(0)), None)
                .create(2, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(1)), None)
                .set_unsigned(WireObjectRef::Id(2), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(2), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(2), WIDTH_KIND + 1, CANVAS_W as f32)
                .set_unsigned(WireObjectRef::Id(2), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(2), HEIGHT_KIND + 1, CANVAS_H as f32)
                .create(3, FILL, Some(WireObjectRef::Id(1)), None)
                .create(4, SOLID_COLOR, Some(WireObjectRef::Id(3)), None)
                .set_color(WireObjectRef::Id(4), SOLID_COLOR_VALUE, 0xFF10_1010)
                .create(
                    10,
                    LAYOUT_COMPONENT,
                    Some(WireObjectRef::Loaded(0)),
                    Some(WireObjectRef::Id(1)),
                )
                .create(11, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(10)), None)
                .set_unsigned(WireObjectRef::Id(11), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(11), POSITION, 2)
                .set_unsigned(WireObjectRef::Id(11), INSET_LEFT_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_LEFT_KIND + 1, 28.0)
                .set_unsigned(WireObjectRef::Id(11), INSET_TOP_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_TOP_KIND + 1, 28.0)
                .set_unsigned(WireObjectRef::Id(11), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, w)
                .set_unsigned(WireObjectRef::Id(11), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, h)
                .create(12, FILL, Some(WireObjectRef::Id(10)), None)
                .create(13, SOLID_COLOR, Some(WireObjectRef::Id(12)), None)
                .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, color)
                .create(14, TYPE_BOX_FILTER, Some(WireObjectRef::Id(10)), None)
                .set_number(WireObjectRef::Id(14), PROP_FILTER_DROP_SHADOW_OFFSET_X, -6.0)
                .set_number(WireObjectRef::Id(14), PROP_FILTER_DROP_SHADOW_OFFSET_Y, -6.0)
                .set_number(WireObjectRef::Id(14), PROP_FILTER_DROP_SHADOW_BLUR, 4.0)
                .set_color(WireObjectRef::Id(14), PROP_FILTER_DROP_SHADOW_COLOR, 0xFFFF_0000)
                .set_number(WireObjectRef::Id(14), PROP_FILTER_SATURATE, 1.2);
            b.finish()
        };
        let (r_anim, f_anim, ab_anim, p_anim) = make_player(false);
        apply_nxcb_batch(p_anim, build_ds_scene(170.0, 120.0, 0xFF00_FFFF));
        let _ = render_rect_layout_scale_readback(r_anim, p_anim, CANVAS_W, CANVAS_H, 1.0);
        let mut ds_anim_px = Vec::new();
        let mut ds_anim_stride = 0usize;
        for step in 0..20u32 {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            b.set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, 100.0 + step as f32)
                .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, 80.0 + step as f32)
                .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, 0xFF00_DC00);
            apply_nxcb_batch(p_anim, b.finish());
            let (px, st) =
                render_rect_layout_scale_readback(r_anim, p_anim, CANVAS_W, CANVAS_H, 1.0);
            ds_anim_px = px;
            ds_anim_stride = st;
        }
        let (r_ref, f_ref, ab_ref, p_ref) = make_player(false);
        apply_nxcb_batch(p_ref, build_ds_scene(119.0, 99.0, 0xFF00_DC00));
        let (ds_ref_px, ds_ref_stride) =
            render_rect_layout_scale_readback(r_ref, p_ref, CANVAS_W, CANVAS_H, 1.0);
        let (diff, dx, dy) =
            max_pixel_diff(&ds_anim_px, ds_anim_stride, &ds_ref_px, ds_ref_stride);
        assert!(
            diff <= 1,
            "bucketed negative-offset drop-shadow diverged from exact cold render: max_diff={diff} at ({dx},{dy})"
        );
        free_player(r_anim, f_anim, ab_anim, p_anim);
        free_player(r_ref, f_ref, ab_ref, p_ref);

        // --- Case 3: `backdrop-filter="blur(16px)"` oscillating over bright yellow spare-capacity strip ---
        let build_bf_scene = |w: f32, h: f32| -> Vec<u8> {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            b.create(1, LAYOUT_COMPONENT, Some(WireObjectRef::Loaded(0)), None)
                .create(2, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(1)), None)
                .set_unsigned(WireObjectRef::Id(2), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(2), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(2), WIDTH_KIND + 1, CANVAS_W as f32)
                .set_unsigned(WireObjectRef::Id(2), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(2), HEIGHT_KIND + 1, CANVAS_H as f32)
                .create(3, FILL, Some(WireObjectRef::Id(1)), None)
                .create(4, SOLID_COLOR, Some(WireObjectRef::Id(3)), None)
                .set_color(WireObjectRef::Id(4), SOLID_COLOR_VALUE, 0xFF14_14F0)
                // Left red band (x=0..80)
                .create(
                    5,
                    LAYOUT_COMPONENT,
                    Some(WireObjectRef::Loaded(0)),
                    Some(WireObjectRef::Id(1)),
                )
                .create(6, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(5)), None)
                .set_unsigned(WireObjectRef::Id(6), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(6), POSITION, 2)
                .set_unsigned(WireObjectRef::Id(6), INSET_LEFT_KIND, 1)
                .set_number(WireObjectRef::Id(6), INSET_LEFT_KIND + 1, 0.0)
                .set_unsigned(WireObjectRef::Id(6), INSET_TOP_KIND, 1)
                .set_number(WireObjectRef::Id(6), INSET_TOP_KIND + 1, 0.0)
                .set_unsigned(WireObjectRef::Id(6), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(6), WIDTH_KIND + 1, 80.0)
                .set_unsigned(WireObjectRef::Id(6), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(6), HEIGHT_KIND + 1, CANVAS_H as f32)
                .create(7, FILL, Some(WireObjectRef::Id(5)), None)
                .create(8, SOLID_COLOR, Some(WireObjectRef::Id(7)), None)
                .set_color(WireObjectRef::Id(8), SOLID_COLOR_VALUE, 0xFFF0_1414)
                // Bright yellow strip at x=190..256 (covered only on oversized frame 0!)
                .create(
                    10,
                    LAYOUT_COMPONENT,
                    Some(WireObjectRef::Loaded(0)),
                    Some(WireObjectRef::Id(1)),
                )
                .create(11, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(10)), None)
                .set_unsigned(WireObjectRef::Id(11), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(11), POSITION, 2)
                .set_unsigned(WireObjectRef::Id(11), INSET_LEFT_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_LEFT_KIND + 1, 190.0)
                .set_unsigned(WireObjectRef::Id(11), INSET_TOP_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_TOP_KIND + 1, 0.0)
                .set_unsigned(WireObjectRef::Id(11), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, 66.0)
                .set_unsigned(WireObjectRef::Id(11), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, CANVAS_H as f32)
                .create(12, FILL, Some(WireObjectRef::Id(10)), None)
                .create(13, SOLID_COLOR, Some(WireObjectRef::Id(12)), None)
                .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, 0xFFFF_FF00)
                // Glass overlay with `backdrop-filter="blur(16px)"`
                .create(
                    20,
                    LAYOUT_COMPONENT,
                    Some(WireObjectRef::Loaded(0)),
                    Some(WireObjectRef::Id(1)),
                )
                .create(21, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(20)), None)
                .set_unsigned(WireObjectRef::Id(21), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(21), POSITION, 2)
                .set_unsigned(WireObjectRef::Id(21), INSET_LEFT_KIND, 1)
                .set_number(WireObjectRef::Id(21), INSET_LEFT_KIND + 1, 20.0)
                .set_unsigned(WireObjectRef::Id(21), INSET_TOP_KIND, 1)
                .set_number(WireObjectRef::Id(21), INSET_TOP_KIND + 1, 20.0)
                .set_unsigned(WireObjectRef::Id(21), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(21), WIDTH_KIND + 1, w)
                .set_unsigned(WireObjectRef::Id(21), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(21), HEIGHT_KIND + 1, h)
                .create(24, TYPE_BOX_FILTER, Some(WireObjectRef::Id(20)), None)
                .set_number(WireObjectRef::Id(24), PROP_BACKDROP_BLUR, 16.0);
            b.finish()
        };
        let (r_anim, f_anim, ab_anim, p_anim) = make_player(false);
        apply_nxcb_batch(p_anim, build_bf_scene(210.0, 140.0));
        let _ = render_rect_layout_scale_readback(r_anim, p_anim, CANVAS_W, CANVAS_H, 1.0);
        for step in 0..20u32 {
            let w = 100.0 + ((step * 3) % 35) as f32;
            let h = 72.0 + ((step * 2) % 24) as f32;
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            b.set_number(WireObjectRef::Id(21), WIDTH_KIND + 1, w)
                .set_number(WireObjectRef::Id(21), HEIGHT_KIND + 1, h);
            apply_nxcb_batch(p_anim, b.finish());
            let _ = render_rect_layout_scale_readback(r_anim, p_anim, CANVAS_W, CANVAS_H, 1.0);
        }
        let mut b_final = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b_final
            .set_number(WireObjectRef::Id(21), WIDTH_KIND + 1, 132.0)
            .set_number(WireObjectRef::Id(21), HEIGHT_KIND + 1, 86.0);
        apply_nxcb_batch(p_anim, b_final.finish());
        let (bf_anim_px, bf_anim_stride) =
            render_rect_layout_scale_readback(r_anim, p_anim, CANVAS_W, CANVAS_H, 1.0);
        let (r_ref, f_ref, ab_ref, p_ref) = make_player(false);
        apply_nxcb_batch(p_ref, build_bf_scene(132.0, 86.0));
        let (bf_ref_px, bf_ref_stride) =
            render_rect_layout_scale_readback(r_ref, p_ref, CANVAS_W, CANVAS_H, 1.0);
        let (diff, dx, dy) =
            max_pixel_diff(&bf_anim_px, bf_anim_stride, &bf_ref_px, bf_ref_stride);
        assert!(
            diff <= 1,
            "bucketed backdrop-filter blur(16px) diverged from exact cold render: max_diff={diff} at ({dx},{dy})"
        );
        free_player(r_anim, f_anim, ab_anim, p_anim);
        free_player(r_ref, f_ref, ab_ref, p_ref);

        // --- Case 4: `PushShaderEffect` (`invert.wgsl`) resizing +1px/frame across 30 frames ---
        let build_se_scene = |w: f32, h: f32, color: u32| -> Vec<u8> {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            b.create(1, LAYOUT_COMPONENT, Some(WireObjectRef::Loaded(0)), None)
                .create(2, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(1)), None)
                .set_unsigned(WireObjectRef::Id(2), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(2), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(2), WIDTH_KIND + 1, CANVAS_W as f32)
                .set_unsigned(WireObjectRef::Id(2), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(2), HEIGHT_KIND + 1, CANVAS_H as f32)
                .create(3, FILL, Some(WireObjectRef::Id(1)), None)
                .create(4, SOLID_COLOR, Some(WireObjectRef::Id(3)), None)
                .set_color(WireObjectRef::Id(4), SOLID_COLOR_VALUE, 0xFF10_1010)
                .create(
                    10,
                    LAYOUT_COMPONENT,
                    Some(WireObjectRef::Loaded(0)),
                    Some(WireObjectRef::Id(1)),
                )
                .create(11, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(10)), None)
                .set_unsigned(WireObjectRef::Id(11), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(11), POSITION, 2)
                .set_unsigned(WireObjectRef::Id(11), INSET_LEFT_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_LEFT_KIND + 1, 20.0)
                .set_unsigned(WireObjectRef::Id(11), INSET_TOP_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_TOP_KIND + 1, 20.0)
                .set_unsigned(WireObjectRef::Id(11), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, w)
                .set_unsigned(WireObjectRef::Id(11), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, h)
                .create(12, FILL, Some(WireObjectRef::Id(10)), None)
                .create(13, SOLID_COLOR, Some(WireObjectRef::Id(12)), None)
                .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, color)
                // Add a crisp 1px-wide vertical red child to verify exact 1:1
                // capture pixel density is preserved (zero bilinear resampling
                // distortion on thin lines/text when `state.front` reuses capacity).
                .create(
                    15,
                    LAYOUT_COMPONENT,
                    Some(WireObjectRef::Loaded(0)),
                    Some(WireObjectRef::Id(10)),
                )
                .create(16, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(15)), None)
                .set_unsigned(WireObjectRef::Id(16), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(16), POSITION, 2)
                .set_unsigned(WireObjectRef::Id(16), INSET_LEFT_KIND, 1)
                .set_number(WireObjectRef::Id(16), INSET_LEFT_KIND + 1, 27.0)
                .set_unsigned(WireObjectRef::Id(16), INSET_TOP_KIND, 1)
                .set_number(WireObjectRef::Id(16), INSET_TOP_KIND + 1, 27.0)
                .set_unsigned(WireObjectRef::Id(16), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(16), WIDTH_KIND + 1, 1.0)
                .set_unsigned(WireObjectRef::Id(16), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(16), HEIGHT_KIND + 1, 40.0)
                .create(17, FILL, Some(WireObjectRef::Id(15)), None)
                .create(18, SOLID_COLOR, Some(WireObjectRef::Id(17)), None)
                .set_color(WireObjectRef::Id(18), SOLID_COLOR_VALUE, 0xFFFF_0000)
                .create(19, TYPE_SHADER_EFFECT, Some(WireObjectRef::Id(10)), None)
                .set_asset(
                    WireObjectRef::Id(19),
                    PROP_SHADER_EFFECT_ASSET_ID,
                    "shaders/invert.wgsl",
                );
            b.finish()
        };
        let (r_anim, f_anim, ab_anim, p_anim) = make_player(true);
        apply_nxcb_batch(p_anim, build_se_scene(180.0, 120.0, 0xFFFF_FF00));
        let _ = render_rect_layout_scale_readback(r_anim, p_anim, CANVAS_W, CANVAS_H, 1.0);
        let mut se_anim_px = Vec::new();
        let mut se_anim_stride = 0usize;
        for step in 0..30u32 {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            b.set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, 100.0 + step as f32)
                .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, 90.0)
                .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, 0xFF00_50F0);
            apply_nxcb_batch(p_anim, b.finish());
            let (px, st) =
                render_rect_layout_scale_readback(r_anim, p_anim, CANVAS_W, CANVAS_H, 1.0);
            se_anim_px = px;
            se_anim_stride = st;
        }
        let (r_ref, f_ref, ab_ref, p_ref) = make_player(true);
        apply_nxcb_batch(p_ref, build_se_scene(129.0, 90.0, 0xFF00_50F0));
        let (se_ref_px, se_ref_stride) =
            render_rect_layout_scale_readback(r_ref, p_ref, CANVAS_W, CANVAS_H, 1.0);
        let (diff, dx, dy) =
            max_pixel_diff(&se_anim_px, se_anim_stride, &se_ref_px, se_ref_stride);
        // Rive's GPU renderer applies +/-1 LSB dithering on RGBA8 writes, so two independent
        // renders (animated mesh composite vs fresh draw_image) can differ by at most 2 LSBs.
        assert!(
            diff <= 2,
            "bucketed PushShaderEffect diverged from exact cold render: max_diff={diff} at ({dx},{dy}) anim={:?} ref={:?}",
            &se_anim_px[dy * se_anim_stride + dx * 4..dy * se_anim_stride + dx * 4 + 4],
            &se_ref_px[dy * se_ref_stride + dx * 4..dy * se_ref_stride + dx * 4 + 4],
        );
        // Explicitly verify zero right/bottom edge bleed from Frame 0's bright yellow box
        // (inverted yellow = BGRA [255, 0, 0, 255]) or transparent padding at x=148 / y=109,
        // and clean background `[16, 16, 16, 255]` immediately outside at x=149 / y=110.
        let sample_bgra = |buf: &[u8], st: usize, x: usize, y: usize| -> [u8; 4] {
            let o = y * st + x * 4;
            [buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]
        };
        for (px, py) in [(148usize, 60usize), (80usize, 109usize), (148usize, 109usize)] {
            let c = sample_bgra(&se_anim_px, se_anim_stride, px, py);
            assert!(
                c[0].abs_diff(15) <= 2 && c[1].abs_diff(175) <= 2 && c[2] >= 253 && c[3] == 255,
                "PushShaderEffect edge pixel ({px},{py}) bled outside active sub-rect: got BGRA {c:?}"
            );
        }
        for (px, py) in [(149usize, 60usize), (80usize, 110usize), (155usize, 60usize)] {
            let c = sample_bgra(&se_anim_px, se_anim_stride, px, py);
            assert!(
                c[0].abs_diff(16) <= 1 && c[1].abs_diff(16) <= 1 && c[2].abs_diff(16) <= 1 && c[3] == 255,
                "PushShaderEffect outside pixel ({px},{py}) expected clean background [16,16,16,255], got BGRA {c:?}"
            );
        }
        free_player(r_anim, f_anim, ab_anim, p_anim);
        free_player(r_ref, f_ref, ab_ref, p_ref);

        // --- Case 5: Rotated (0.15 rad) bucketed `shader-effect` AND `filter="saturate(0.9)"` ---
        // Verifies `draw_subrect_image` analytic path-clipped skirt preserves identical
        // antialiased edge coverage to exact-size `draw_image` on rotated composites.
        const PROP_ROTATION: u16 = 15;
        let build_rot_se_scene = |w: f32, h: f32, color: u32| -> Vec<u8> {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            b.create(1, LAYOUT_COMPONENT, Some(WireObjectRef::Loaded(0)), None)
                .create(2, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(1)), None)
                .set_unsigned(WireObjectRef::Id(2), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(2), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(2), WIDTH_KIND + 1, CANVAS_W as f32)
                .set_unsigned(WireObjectRef::Id(2), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(2), HEIGHT_KIND + 1, CANVAS_H as f32)
                .create(3, FILL, Some(WireObjectRef::Id(1)), None)
                .create(4, SOLID_COLOR, Some(WireObjectRef::Id(3)), None)
                .set_color(WireObjectRef::Id(4), SOLID_COLOR_VALUE, 0xFF10_1010)
                .create(
                    10,
                    LAYOUT_COMPONENT,
                    Some(WireObjectRef::Loaded(0)),
                    Some(WireObjectRef::Id(1)),
                )
                .set_number(WireObjectRef::Id(10), PROP_ROTATION, 0.15)
                .create(11, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(10)), None)
                .set_unsigned(WireObjectRef::Id(11), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(11), POSITION, 2)
                .set_unsigned(WireObjectRef::Id(11), INSET_LEFT_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_LEFT_KIND + 1, 30.0)
                .set_unsigned(WireObjectRef::Id(11), INSET_TOP_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_TOP_KIND + 1, 24.0)
                .set_unsigned(WireObjectRef::Id(11), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, w)
                .set_unsigned(WireObjectRef::Id(11), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, h)
                .create(12, FILL, Some(WireObjectRef::Id(10)), None)
                .create(13, SOLID_COLOR, Some(WireObjectRef::Id(12)), None)
                .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, color)
                .create(14, TYPE_SHADER_EFFECT, Some(WireObjectRef::Id(10)), None)
                .set_asset(
                    WireObjectRef::Id(14),
                    PROP_SHADER_EFFECT_ASSET_ID,
                    "shaders/invert.wgsl",
                );
            b.finish()
        };
        let (r_anim, f_anim, ab_anim, p_anim) = make_player(true);
        apply_nxcb_batch(p_anim, build_rot_se_scene(170.0, 110.0, 0xFFFF_FF00));
        let _ = render_rect_layout_scale_readback(r_anim, p_anim, CANVAS_W, CANVAS_H, 1.0);
        let mut b_shrink = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b_shrink
            .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, 110.0)
            .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, 80.0)
            .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, 0xFF00_50F0);
        apply_nxcb_batch(p_anim, b_shrink.finish());
        let (rot_se_anim_px, rot_se_anim_stride) =
            render_rect_layout_scale_readback(r_anim, p_anim, CANVAS_W, CANVAS_H, 1.0);
        let (r_ref, f_ref, ab_ref, p_ref) = make_player(true);
        apply_nxcb_batch(p_ref, build_rot_se_scene(110.0, 80.0, 0xFF00_50F0));
        let (rot_se_ref_px, rot_se_ref_stride) =
            render_rect_layout_scale_readback(r_ref, p_ref, CANVAS_W, CANVAS_H, 1.0);
        let (diff, dx, dy) = max_pixel_diff(
            &rot_se_anim_px,
            rot_se_anim_stride,
            &rot_se_ref_px,
            rot_se_ref_stride,
        );
        assert!(
            diff <= 2,
            "rotated bucketed shader-effect lost antialiased edges: max_diff={diff} at ({dx},{dy})"
        );
        free_player(r_anim, f_anim, ab_anim, p_anim);
        free_player(r_ref, f_ref, ab_ref, p_ref);

        let build_rot_sat_scene = |w: f32, h: f32, color: u32| -> Vec<u8> {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            b.create(1, LAYOUT_COMPONENT, Some(WireObjectRef::Loaded(0)), None)
                .create(2, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(1)), None)
                .set_unsigned(WireObjectRef::Id(2), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(2), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(2), WIDTH_KIND + 1, CANVAS_W as f32)
                .set_unsigned(WireObjectRef::Id(2), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(2), HEIGHT_KIND + 1, CANVAS_H as f32)
                .create(3, FILL, Some(WireObjectRef::Id(1)), None)
                .create(4, SOLID_COLOR, Some(WireObjectRef::Id(3)), None)
                .set_color(WireObjectRef::Id(4), SOLID_COLOR_VALUE, 0xFF10_1010)
                .create(
                    10,
                    LAYOUT_COMPONENT,
                    Some(WireObjectRef::Loaded(0)),
                    Some(WireObjectRef::Id(1)),
                )
                .set_number(WireObjectRef::Id(10), PROP_ROTATION, 0.15)
                .create(11, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(10)), None)
                .set_unsigned(WireObjectRef::Id(11), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(11), POSITION, 2)
                .set_unsigned(WireObjectRef::Id(11), INSET_LEFT_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_LEFT_KIND + 1, 30.0)
                .set_unsigned(WireObjectRef::Id(11), INSET_TOP_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_TOP_KIND + 1, 24.0)
                .set_unsigned(WireObjectRef::Id(11), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, w)
                .set_unsigned(WireObjectRef::Id(11), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, h)
                .create(12, FILL, Some(WireObjectRef::Id(10)), None)
                .create(13, SOLID_COLOR, Some(WireObjectRef::Id(12)), None)
                .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, color)
                .create(14, TYPE_BOX_FILTER, Some(WireObjectRef::Id(10)), None)
                .set_number(WireObjectRef::Id(14), PROP_FILTER_SATURATE, 0.9);
            b.finish()
        };
        let (r_anim, f_anim, ab_anim, p_anim) = make_player(false);
        apply_nxcb_batch(p_anim, build_rot_sat_scene(170.0, 110.0, 0xFFFF_00FF));
        let _ = render_rect_layout_scale_readback(r_anim, p_anim, CANVAS_W, CANVAS_H, 1.0);
        let mut b_sat_shrink = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b_sat_shrink
            .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, 110.0)
            .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, 80.0)
            .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, 0xFF00_DC00);
        apply_nxcb_batch(p_anim, b_sat_shrink.finish());
        let (rot_sat_anim_px, rot_sat_anim_stride) =
            render_rect_layout_scale_readback(r_anim, p_anim, CANVAS_W, CANVAS_H, 1.0);
        let (r_ref, f_ref, ab_ref, p_ref) = make_player(false);
        apply_nxcb_batch(p_ref, build_rot_sat_scene(110.0, 80.0, 0xFF00_DC00));
        let (rot_sat_ref_px, rot_sat_ref_stride) =
            render_rect_layout_scale_readback(r_ref, p_ref, CANVAS_W, CANVAS_H, 1.0);
        let (diff, dx, dy) = max_pixel_diff(
            &rot_sat_anim_px,
            rot_sat_anim_stride,
            &rot_sat_ref_px,
            rot_sat_ref_stride,
        );
        assert!(
            diff <= 2,
            "rotated bucketed saturate(0.9) filter lost antialiased edges: max_diff={diff} at ({dx},{dy})"
        );
        free_player(r_anim, f_anim, ab_anim, p_anim);
        free_player(r_ref, f_ref, ab_ref, p_ref);

        // --- Case 6: Fractional axis-aligned position (30.2, 24.3) corner AA parity ---
        let build_frac_sat_scene = |w: f32, h: f32, color: u32| -> Vec<u8> {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            b.create(1, LAYOUT_COMPONENT, Some(WireObjectRef::Loaded(0)), None)
                .create(2, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(1)), None)
                .set_unsigned(WireObjectRef::Id(2), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(2), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(2), WIDTH_KIND + 1, CANVAS_W as f32)
                .set_unsigned(WireObjectRef::Id(2), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(2), HEIGHT_KIND + 1, CANVAS_H as f32)
                .create(3, FILL, Some(WireObjectRef::Id(1)), None)
                .create(4, SOLID_COLOR, Some(WireObjectRef::Id(3)), None)
                .set_color(WireObjectRef::Id(4), SOLID_COLOR_VALUE, 0xFF10_1010)
                .create(
                    10,
                    LAYOUT_COMPONENT,
                    Some(WireObjectRef::Loaded(0)),
                    Some(WireObjectRef::Id(1)),
                )
                .create(11, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(10)), None)
                .set_unsigned(WireObjectRef::Id(11), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(11), POSITION, 2)
                .set_unsigned(WireObjectRef::Id(11), INSET_LEFT_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_LEFT_KIND + 1, 30.2)
                .set_unsigned(WireObjectRef::Id(11), INSET_TOP_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_TOP_KIND + 1, 24.3)
                .set_unsigned(WireObjectRef::Id(11), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, w)
                .set_unsigned(WireObjectRef::Id(11), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, h)
                .create(12, FILL, Some(WireObjectRef::Id(10)), None)
                .create(13, SOLID_COLOR, Some(WireObjectRef::Id(12)), None)
                .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, color)
                .create(14, TYPE_BOX_FILTER, Some(WireObjectRef::Id(10)), None)
                .set_number(WireObjectRef::Id(14), PROP_FILTER_SATURATE, 0.9);
            b.finish()
        };
        let (r_anim, f_anim, ab_anim, p_anim) = make_player(false);
        apply_nxcb_batch(p_anim, build_frac_sat_scene(170.0, 110.0, 0xFFFF_00FF));
        let _ = render_rect_layout_scale_readback(r_anim, p_anim, CANVAS_W, CANVAS_H, 1.0);
        let mut b_frac_shrink = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b_frac_shrink
            .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, 110.0)
            .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, 80.0)
            .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, 0xFF00_DC00);
        apply_nxcb_batch(p_anim, b_frac_shrink.finish());
        let (frac_anim_px, frac_anim_stride) =
            render_rect_layout_scale_readback(r_anim, p_anim, CANVAS_W, CANVAS_H, 1.0);
        let (r_ref, f_ref, ab_ref, p_ref) = make_player(false);
        apply_nxcb_batch(p_ref, build_frac_sat_scene(110.0, 80.0, 0xFF00_DC00));
        let (frac_ref_px, frac_ref_stride) =
            render_rect_layout_scale_readback(r_ref, p_ref, CANVAS_W, CANVAS_H, 1.0);
        let (diff, dx, dy) = max_pixel_diff(
            &frac_anim_px,
            frac_anim_stride,
            &frac_ref_px,
            frac_ref_stride,
        );
        assert!(
            diff <= 2,
            "fractional-position bucketed filter diverged at corner: max_diff={diff} at ({dx},{dy})"
        );
        free_player(r_anim, f_anim, ab_anim, p_anim);
        free_player(r_ref, f_ref, ab_ref, p_ref);

        // --- Case 7: Rotated filtered child inside a 10x scaled filtered parent ---
        // Verifies the clamped-UV skirt covers the full AA fringe inside an enclosing
        // offscreen capture whose `capture_xform` cancels the ancestor's 10x scale.
        const PROP_SCALE_X: u16 = 16;
        const PROP_SCALE_Y: u16 = 17;
        let build_scaled_parent_scene = |child_w: f32, child_h: f32, color: u32| -> Vec<u8> {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            b.create(1, LAYOUT_COMPONENT, Some(WireObjectRef::Loaded(0)), None)
                .create(2, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(1)), None)
                .set_unsigned(WireObjectRef::Id(2), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(2), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(2), WIDTH_KIND + 1, CANVAS_W as f32)
                .set_unsigned(WireObjectRef::Id(2), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(2), HEIGHT_KIND + 1, CANVAS_H as f32)
                .create(3, FILL, Some(WireObjectRef::Id(1)), None)
                .create(4, SOLID_COLOR, Some(WireObjectRef::Id(3)), None)
                .set_color(WireObjectRef::Id(4), SOLID_COLOR_VALUE, 0xFF10_1010)
                // 10x scaled filtered parent (18x12 pt -> 180x120 screen px)
                .create(
                    10,
                    LAYOUT_COMPONENT,
                    Some(WireObjectRef::Loaded(0)),
                    Some(WireObjectRef::Id(1)),
                )
                .set_number(WireObjectRef::Id(10), PROP_SCALE_X, 10.0)
                .set_number(WireObjectRef::Id(10), PROP_SCALE_Y, 10.0)
                .create(11, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(10)), None)
                .set_unsigned(WireObjectRef::Id(11), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(11), POSITION, 2)
                .set_unsigned(WireObjectRef::Id(11), INSET_LEFT_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_LEFT_KIND + 1, 10.0)
                .set_unsigned(WireObjectRef::Id(11), INSET_TOP_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_TOP_KIND + 1, 10.0)
                .set_unsigned(WireObjectRef::Id(11), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, 18.0)
                .set_unsigned(WireObjectRef::Id(11), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, 12.0)
                .create(12, TYPE_BOX_FILTER, Some(WireObjectRef::Id(10)), None)
                .set_number(WireObjectRef::Id(12), PROP_FILTER_SATURATE, 0.95)
                // Rotated filtered child inside the 10x scaled parent
                .create(
                    20,
                    LAYOUT_COMPONENT,
                    Some(WireObjectRef::Loaded(0)),
                    Some(WireObjectRef::Id(10)),
                )
                .set_number(WireObjectRef::Id(20), PROP_ROTATION, 0.15)
                .create(21, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(20)), None)
                .set_unsigned(WireObjectRef::Id(21), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(21), POSITION, 2)
                .set_unsigned(WireObjectRef::Id(21), INSET_LEFT_KIND, 1)
                .set_number(WireObjectRef::Id(21), INSET_LEFT_KIND + 1, 2.0)
                .set_unsigned(WireObjectRef::Id(21), INSET_TOP_KIND, 1)
                .set_number(WireObjectRef::Id(21), INSET_TOP_KIND + 1, 2.0)
                .set_unsigned(WireObjectRef::Id(21), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(21), WIDTH_KIND + 1, child_w)
                .set_unsigned(WireObjectRef::Id(21), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(21), HEIGHT_KIND + 1, child_h)
                .create(22, FILL, Some(WireObjectRef::Id(20)), None)
                .create(23, SOLID_COLOR, Some(WireObjectRef::Id(22)), None)
                .set_color(WireObjectRef::Id(23), SOLID_COLOR_VALUE, color)
                .create(24, TYPE_BOX_FILTER, Some(WireObjectRef::Id(20)), None)
                .set_number(WireObjectRef::Id(24), PROP_FILTER_SATURATE, 0.9);
            b.finish()
        };
        let (r_anim, f_anim, ab_anim, p_anim) = make_player(false);
        apply_nxcb_batch(p_anim, build_scaled_parent_scene(14.0, 9.0, 0xFFFF_00FF));
        let _ = render_rect_layout_scale_readback(r_anim, p_anim, CANVAS_W, CANVAS_H, 1.0);
        let mut b_sc_shrink = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b_sc_shrink
            .set_number(WireObjectRef::Id(21), WIDTH_KIND + 1, 10.0)
            .set_number(WireObjectRef::Id(21), HEIGHT_KIND + 1, 7.0)
            .set_color(WireObjectRef::Id(23), SOLID_COLOR_VALUE, 0xFF00_DC00);
        apply_nxcb_batch(p_anim, b_sc_shrink.finish());
        let (sc_anim_px, sc_anim_stride) =
            render_rect_layout_scale_readback(r_anim, p_anim, CANVAS_W, CANVAS_H, 1.0);
        let (r_ref, f_ref, ab_ref, p_ref) = make_player(false);
        apply_nxcb_batch(p_ref, build_scaled_parent_scene(10.0, 7.0, 0xFF00_DC00));
        let (sc_ref_px, sc_ref_stride) =
            render_rect_layout_scale_readback(r_ref, p_ref, CANVAS_W, CANVAS_H, 1.0);
        let (diff, dx, dy) =
            max_pixel_diff(&sc_anim_px, sc_anim_stride, &sc_ref_px, sc_ref_stride);
        assert!(
            diff <= 2,
            "rotated bucketed child inside 10x scaled filtered parent diverged: max_diff={diff} at ({dx},{dy})"
        );
        free_player(r_anim, f_anim, ab_anim, p_anim);
        free_player(r_ref, f_ref, ab_ref, p_ref);

        // --- Case 8: `PushShaderEffect` with out-of-bounds UV offset (`in.uv + 0.06`) ---
        // Verifies 64px-bucketed `nux_layer` sub-rect sampling via `_nux_layer_uv` scales
        // AND clamps strictly inside `[0.5 / backing, (active - 0.5) / backing]` after
        // growing 145x95 -> 180x120 bright magenta (allocating padded 256x192 bucket) and
        // shrinking to 130x90 two-tone source (left half 0xFF00_DC40 green, right half
        // 0xFF20_DC80 seafoam) inside the SAME padded canvas. Both shaders apply an
        // unmistakable channel permutation `(c.b, c.r, c.g, c.a)` so unshaded fallback
        // cannot masquerade as success:
        // 1. Matches an independent unrewritten exact-size reference shader (`textureDimensions`
        //    forces `supports_layer_subrect == false` -> guaranteed exact 130x90 capture).
        // 2. Independently verifies transformed BGRA pixels on BOTH halves AND at the right /
        //    bottom edges (proving both UV scaling across the midpoint seam AND zero
        //    transparent or stale-magenta bleed where `in.uv + 0.06 > 1.0`).
        const OFFSET_EFFECT_WGSL: &str = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let a = textureSample(nux_layer, nux_sampler, in.uv + vec2<f32>(0.06, 0.06));
    let b = textureSample(nux_layer, nux_sampler, in.uv - vec2<f32>(0.06, 0.06));
    let c = (a + b) * 0.5;
    return vec4<f32>(c.b, c.r, c.g, c.a);
}
"#;
        const EXACT_REF_OFFSET_WGSL: &str = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let dims = vec2<f32>(textureDimensions(nux_layer));
    let a = textureSample(nux_layer, nux_sampler, in.uv + vec2<f32>(0.06, 0.06));
    let b = textureSample(nux_layer, nux_sampler, in.uv - vec2<f32>(0.06, 0.06));
    let c = (a + b) * 0.5;
    return vec4<f32>(c.b, c.r, c.g, c.a + dims.x * 0.0);
}
"#;
        let offset_rstb = compile_hook_shader_asset(
            OFFSET_EFFECT_WGSL,
            ShaderHookKind::LayerEffect,
            ShaderGeometryKind::Quad,
        )
        .expect("compile offset_effect.wgsl");
        let exact_ref_rstb = compile_hook_shader_asset(
            EXACT_REF_OFFSET_WGSL,
            ShaderHookKind::LayerEffect,
            ShaderGeometryKind::Quad,
        )
        .expect("compile exact_ref_offset.wgsl");

        let make_offset_player = |shader_bytes: &[u8]| {
            let (r, file, orig_ab, orig_p) = make_player(false);
            unsafe {
                assert_eq!(nux_player_free(orig_p), NuxStatus::Ok);
                assert_eq!(nux_artboard_instance_free(orig_ab), NuxStatus::Ok);
            }
            let name = "shaders/offset.wgsl";
            let view = NuxStringView {
                data: name.as_ptr().cast(),
                len: name.len(),
            };
            assert_eq!(
                unsafe {
                    nux_file_register_shader_with_trusted_native_shaders(
                        file,
                        view,
                        shader_bytes.as_ptr(),
                        shader_bytes.len(),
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
            (r, file, artboard, player)
        };
        let build_offset_se = |w: f32, h: f32, left_color: u32, right_color: u32| -> Vec<u8> {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            b.create(1, LAYOUT_COMPONENT, Some(WireObjectRef::Loaded(0)), None)
                .create(2, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(1)), None)
                .set_unsigned(WireObjectRef::Id(2), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(2), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(2), WIDTH_KIND + 1, CANVAS_W as f32)
                .set_unsigned(WireObjectRef::Id(2), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(2), HEIGHT_KIND + 1, CANVAS_H as f32)
                .create(3, FILL, Some(WireObjectRef::Id(1)), None)
                .create(4, SOLID_COLOR, Some(WireObjectRef::Id(3)), None)
                .set_color(WireObjectRef::Id(4), SOLID_COLOR_VALUE, 0xFF10_1010)
                .create(
                    10,
                    LAYOUT_COMPONENT,
                    Some(WireObjectRef::Loaded(0)),
                    Some(WireObjectRef::Id(1)),
                )
                .create(11, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(10)), None)
                .set_unsigned(WireObjectRef::Id(11), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(11), POSITION, 2)
                .set_unsigned(WireObjectRef::Id(11), INSET_LEFT_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_LEFT_KIND + 1, 20.0)
                .set_unsigned(WireObjectRef::Id(11), INSET_TOP_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_TOP_KIND + 1, 20.0)
                .set_unsigned(WireObjectRef::Id(11), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, w)
                .set_unsigned(WireObjectRef::Id(11), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, h)
                .create(12, FILL, Some(WireObjectRef::Id(10)), None)
                .create(13, SOLID_COLOR, Some(WireObjectRef::Id(12)), None)
                .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, left_color)
                // Right-half child strip (`x = w/2..w`) so UV scaling errors shift the seam!
                .create(15, LAYOUT_COMPONENT, Some(WireObjectRef::Id(10)), None)
                .create(16, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(15)), None)
                .set_unsigned(WireObjectRef::Id(16), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(16), POSITION, 2)
                .set_unsigned(WireObjectRef::Id(16), INSET_LEFT_KIND, 1)
                .set_number(WireObjectRef::Id(16), INSET_LEFT_KIND + 1, w * 0.5)
                .set_unsigned(WireObjectRef::Id(16), INSET_TOP_KIND, 1)
                .set_number(WireObjectRef::Id(16), INSET_TOP_KIND + 1, 0.0)
                .set_unsigned(WireObjectRef::Id(16), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(16), WIDTH_KIND + 1, w * 0.5)
                .set_unsigned(WireObjectRef::Id(16), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(16), HEIGHT_KIND + 1, h)
                .create(17, FILL, Some(WireObjectRef::Id(15)), None)
                .create(18, SOLID_COLOR, Some(WireObjectRef::Id(17)), None)
                .set_color(WireObjectRef::Id(18), SOLID_COLOR_VALUE, right_color)
                .create(19, TYPE_SHADER_EFFECT, Some(WireObjectRef::Id(10)), None)
                .set_asset(
                    WireObjectRef::Id(19),
                    PROP_SHADER_EFFECT_ASSET_ID,
                    "shaders/offset.wgsl",
                );
            b.finish()
        };
        let (r_off, f_off, ab_off, p_off) = make_offset_player(&offset_rstb);
        // Frame 0: cold exact 145x95 magenta.
        apply_nxcb_batch(p_off, build_offset_se(145.0, 95.0, 0xFFFF_00FF, 0xFFFF_00FF));
        let _ = render_rect_layout_scale_readback(r_off, p_off, CANVAS_W, CANVAS_H, 1.0);
        // Frame 1: grow to 180x120 bright magenta -> allocates padded 64px bucket (256x192).
        {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            b.set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, 180.0)
                .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, 120.0)
                .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, 0xFFFF_00FF)
                .set_number(WireObjectRef::Id(16), INSET_LEFT_KIND + 1, 90.0)
                .set_number(WireObjectRef::Id(16), WIDTH_KIND + 1, 90.0)
                .set_number(WireObjectRef::Id(16), HEIGHT_KIND + 1, 120.0)
                .set_color(WireObjectRef::Id(18), SOLID_COLOR_VALUE, 0xFFFF_00FF);
            apply_nxcb_batch(p_off, b.finish());
            let _ = render_rect_layout_scale_readback(r_off, p_off, CANVAS_W, CANVAS_H, 1.0);
        }
        // Frames 2..4: shrink to 130x90 two-tone source (left=0xFF00_DC40, right=0xFF20_DC80)
        // inside the SAME 256x192 bucket.
        let mut off_anim_px = Vec::new();
        let mut off_anim_stride = 0usize;
        for (bw, bh) in [(160.0f32, 110.0f32), (130.0, 110.0), (130.0, 90.0)] {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            b.set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, bw)
                .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, bh)
                .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, 0xFF00_DC40)
                .set_number(WireObjectRef::Id(16), INSET_LEFT_KIND + 1, bw * 0.5)
                .set_number(WireObjectRef::Id(16), WIDTH_KIND + 1, bw * 0.5)
                .set_number(WireObjectRef::Id(16), HEIGHT_KIND + 1, bh)
                .set_color(WireObjectRef::Id(18), SOLID_COLOR_VALUE, 0xFF20_DC80);
            apply_nxcb_batch(p_off, b.finish());
            let (px, st) =
                render_rect_layout_scale_readback(r_off, p_off, CANVAS_W, CANVAS_H, 1.0);
            off_anim_px = px;
            off_anim_stride = st;
        }
        // Independent exact-size reference using unrewritten shader (`supports_layer_subrect == false`).
        let (r_off_ref, f_off_ref, ab_off_ref, p_off_ref) = make_offset_player(&exact_ref_rstb);
        apply_nxcb_batch(p_off_ref, build_offset_se(130.0, 90.0, 0xFF00_DC40, 0xFF20_DC80));
        let (off_ref_px, off_ref_stride) =
            render_rect_layout_scale_readback(r_off_ref, p_off_ref, CANVAS_W, CANVAS_H, 1.0);
        let (diff, dx, dy) =
            max_pixel_diff(&off_anim_px, off_anim_stride, &off_ref_px, off_ref_stride);
        assert!(
            diff <= 2,
            "UV-offset PushShaderEffect on bucketed nux_layer bled or diverged from independent exact-size shader: max_diff={diff} at ({dx},{dy})"
        );
        // Independently assert channel-swapped `(c.b, c.r, c.g, c.a)` BGRA8Unorm outputs!
        // Left half source RGB(0, 220, 64) -> shader outputs RGB(64, 0, 220) = BGRA [220, 0, 64, 255].
        // Right half source RGB(32, 220, 128) -> shader outputs RGB(128, 32, 220) = BGRA [220, 32, 128, 255].
        // (Proves the rewritten shader actually executed, UV scale positioned the seam at x=85,
        // and edge clamping blocked transparent/stale-magenta bleed at x=149, y=109!)
        for (px_x, px_y) in [(30usize, 60usize), (65, 108)] {
            let off = px_y * off_anim_stride + px_x * 4;
            let [b, g, r, a] = [
                off_anim_px[off],
                off_anim_px[off + 1],
                off_anim_px[off + 2],
                off_anim_px[off + 3],
            ];
            assert!(
                (216..=224).contains(&b) && g <= 3 && (60..=68).contains(&r) && a == 255,
                "PushShaderEffect left-half transformed pixel ({px_x},{px_y}) wrong: BGRA=[{b},{g},{r},{a}]"
            );
        }
        for (px_x, px_y) in [(115usize, 60usize), (148, 108), (149, 109), (145, 65)] {
            let off = px_y * off_anim_stride + px_x * 4;
            let [b, g, r, a] = [
                off_anim_px[off],
                off_anim_px[off + 1],
                off_anim_px[off + 2],
                off_anim_px[off + 3],
            ];
            assert!(
                (216..=224).contains(&b)
                    && (28..=36).contains(&g)
                    && (124..=132).contains(&r)
                    && a == 255,
                "PushShaderEffect right/bottom-edge transformed pixel ({px_x},{px_y}) bled or fell back: BGRA=[{b},{g},{r},{a}]"
            );
        }
        free_player(r_off, f_off, ab_off, p_off);
        free_player(r_off_ref, f_off_ref, ab_off_ref, p_off_ref);

        // --- Case 9: Nested `BackdropRoot` growing 145x95 -> 180x120 bright magenta (padded
        // 64px bucket) -> shrinking to 130x90 green ---
        // Exercises Site 5 (`PushBackdropRoot` non-root) through 64px-bucketed OffscreenTargetPool
        // with a child `backdrop-filter: blur(8px)` sampling right up to the active right/bottom edge,
        // verified against BOTH a cold exact-size 130x90 render AND direct right/bottom-edge BGRA bounds.
        let build_nested_bd = |w: f32, h: f32, fill: u32| -> Vec<u8> {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            b.create(1, LAYOUT_COMPONENT, Some(WireObjectRef::Loaded(0)), None)
                .create(2, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(1)), None)
                .set_unsigned(WireObjectRef::Id(2), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(2), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(2), WIDTH_KIND + 1, CANVAS_W as f32)
                .set_unsigned(WireObjectRef::Id(2), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(2), HEIGHT_KIND + 1, CANVAS_H as f32)
                .create(3, FILL, Some(WireObjectRef::Id(1)), None)
                .create(4, SOLID_COLOR, Some(WireObjectRef::Id(3)), None)
                .set_color(WireObjectRef::Id(4), SOLID_COLOR_VALUE, 0xFF10_1820)
                // Nested BackdropRoot container (has own backdrop-filter + child backdrop-filter).
                .create(
                    10,
                    LAYOUT_COMPONENT,
                    Some(WireObjectRef::Loaded(0)),
                    Some(WireObjectRef::Id(1)),
                )
                .create(11, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(10)), None)
                .set_unsigned(WireObjectRef::Id(11), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(11), POSITION, 2)
                .set_unsigned(WireObjectRef::Id(11), INSET_LEFT_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_LEFT_KIND + 1, 20.0)
                .set_unsigned(WireObjectRef::Id(11), INSET_TOP_KIND, 1)
                .set_number(WireObjectRef::Id(11), INSET_TOP_KIND + 1, 20.0)
                .set_unsigned(WireObjectRef::Id(11), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, w)
                .set_unsigned(WireObjectRef::Id(11), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, h)
                .create(12, FILL, Some(WireObjectRef::Id(10)), None)
                .create(13, SOLID_COLOR, Some(WireObjectRef::Id(12)), None)
                .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, fill)
                .create(14, TYPE_BOX_FILTER, Some(WireObjectRef::Id(10)), None)
                .set_number(WireObjectRef::Id(14), PROP_BACKDROP_BLUR, 4.0)
                // Inner child glass box touching the right/bottom edge of the nested backdrop root.
                .create(
                    20,
                    LAYOUT_COMPONENT,
                    Some(WireObjectRef::Id(10)),
                    None,
                )
                .create(21, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(20)), None)
                .set_unsigned(WireObjectRef::Id(21), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(21), POSITION, 2)
                .set_unsigned(WireObjectRef::Id(21), INSET_LEFT_KIND, 1)
                .set_number(WireObjectRef::Id(21), INSET_LEFT_KIND + 1, (w - 40.0).max(0.0))
                .set_unsigned(WireObjectRef::Id(21), INSET_TOP_KIND, 1)
                .set_number(WireObjectRef::Id(21), INSET_TOP_KIND + 1, (h - 40.0).max(0.0))
                .set_unsigned(WireObjectRef::Id(21), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(21), WIDTH_KIND + 1, 40.0)
                .set_unsigned(WireObjectRef::Id(21), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(21), HEIGHT_KIND + 1, 40.0)
                .create(22, FILL, Some(WireObjectRef::Id(20)), None)
                .create(23, SOLID_COLOR, Some(WireObjectRef::Id(22)), None)
                .set_color(WireObjectRef::Id(23), SOLID_COLOR_VALUE, 0x30FF_FFFF)
                .create(24, TYPE_BOX_FILTER, Some(WireObjectRef::Id(20)), None)
                .set_number(WireObjectRef::Id(24), PROP_BACKDROP_BLUR, 8.0);
            b.finish()
        };
        let (r_nbd, f_nbd, ab_nbd, p_nbd) = make_player(false);
        // Frame 0: cold exact 145x95 magenta; Frame 1: grow to 180x120 magenta (allocates 256x192 bucket).
        apply_nxcb_batch(p_nbd, build_nested_bd(145.0, 95.0, 0xFFFF_00FF));
        let _ = render_rect_layout_scale_readback(r_nbd, p_nbd, CANVAS_W, CANVAS_H, 1.0);
        let mut b_nbd_grow = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b_nbd_grow
            .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, 180.0)
            .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, 120.0)
            .set_number(WireObjectRef::Id(21), INSET_LEFT_KIND + 1, 140.0)
            .set_number(WireObjectRef::Id(21), INSET_TOP_KIND + 1, 80.0);
        apply_nxcb_batch(p_nbd, b_nbd_grow.finish());
        let _ = render_rect_layout_scale_readback(r_nbd, p_nbd, CANVAS_W, CANVAS_H, 1.0);
        // Frame 2: shrink to 130x90 green (reuses 256x192 bucket).
        let mut b_nbd_shrink = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b_nbd_shrink
            .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, 130.0)
            .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, 90.0)
            .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, 0xFF00_CC44)
            .set_number(WireObjectRef::Id(21), INSET_LEFT_KIND + 1, 90.0)
            .set_number(WireObjectRef::Id(21), INSET_TOP_KIND + 1, 50.0);
        apply_nxcb_batch(p_nbd, b_nbd_shrink.finish());
        let (nbd_anim_px, nbd_anim_stride) =
            render_rect_layout_scale_readback(r_nbd, p_nbd, CANVAS_W, CANVAS_H, 1.0);
        // Cold exact-size 130x90 reference (no bucket padding on cold mount).
        let (r_nbd_ref, f_nbd_ref, ab_nbd_ref, p_nbd_ref) = make_player(false);
        apply_nxcb_batch(p_nbd_ref, build_nested_bd(130.0, 90.0, 0xFF00_CC44));
        let (nbd_ref_px, nbd_ref_stride) =
            render_rect_layout_scale_readback(r_nbd_ref, p_nbd_ref, CANVAS_W, CANVAS_H, 1.0);
        let (diff, dx, dy) =
            max_pixel_diff(&nbd_anim_px, nbd_anim_stride, &nbd_ref_px, nbd_ref_stride);
        assert!(
            diff <= 2,
            "nested bucketed BackdropRoot bled or diverged from cold exact render: max_diff={diff} at ({dx},{dy})"
        );
        // Independently assert right/bottom-edge glass pixels over green 0xFF00_CC44 + 0x30FFFFFF
        // (~BGRA [103, 214, 48, 255]) show zero darkening from transparent padding and zero magenta bleed.
        for (px_x, px_y) in [(148usize, 108usize), (135, 95), (148, 85), (125, 108)] {
            let off = px_y * nbd_anim_stride + px_x * 4;
            let [b, g, r, a] = [
                nbd_anim_px[off],
                nbd_anim_px[off + 1],
                nbd_anim_px[off + 2],
                nbd_anim_px[off + 3],
            ];
            assert!(
                r <= 65 && g >= 195 && b >= 80 && a >= 250,
                "nested BackdropRoot glass edge pixel ({px_x},{px_y}) bled padding/stale pixels: BGRA=[{b},{g},{r},{a}]"
            );
        }
        free_player(r_nbd, f_nbd, ab_nbd, p_nbd);
        free_player(r_nbd_ref, f_nbd_ref, ab_nbd_ref, p_nbd_ref);
    });
}

#[cfg(all(feature = "apple-authored-msl", feature = "scripting"))]
#[test]
fn direct_ore_backdrop_elision_matches_scene_tex_pixels_and_handles_bucketed_and_fallback_cases_on_metal()
{
    use primer_folder::{ShaderGeometryKind, ShaderHookKind, compile_hook_shader_asset};
    use runtime_test_support::nxcb_wire::{WireCommandBuffer, WireObjectRef};

    const LAYOUT_COMPONENT: u16 = 409;
    const LAYOUT_CSS_STYLE: u16 = 61000;
    const DISPLAY: u16 = 61000;
    const POSITION: u16 = 61002;
    const OVERFLOW_X: u16 = 61003;
    const OVERFLOW_Y: u16 = 61004;
    const WIDTH_KIND: u16 = 61021;
    const HEIGHT_KIND: u16 = 61024;
    const INSET_TOP_KIND: u16 = 61051;
    const INSET_LEFT_KIND: u16 = 61060;
    const Z_INDEX_KIND: u16 = 61099;
    const Z_INDEX: u16 = 61100;
    const PROP_ROTATION: u16 = 15;
    const FILL: u16 = 20;
    const SOLID_COLOR: u16 = 18;
    const SOLID_COLOR_VALUE: u16 = 37;
    const TYPE_BOX_FILTER: u16 = 61006;
    const PROP_BACKDROP_BLUR: u16 = 61132;
    const TYPE_SHADER_DRAWABLE: u16 = 63000;
    const PROP_SHADER_DRAWABLE_ASSET_ID: u16 = 63000;
    const TYPE_SHADER_EFFECT: u16 = 63001;
    const PROP_SHADER_EFFECT_ASSET_ID: u16 = 63010;
    const TYPE_SCENE3D: u16 = 63100;
    const PROP_SCENE3D_SCRIPT_ASSET_ID: u16 = 63100;

    // High-contrast diagonal gradient + crisp vertical stripe so blur kernel mismatches,
    // coordinate offsets, or spare-capacity UV bleed show up immediately as >1 LSB error.
    const GRADIENT_SURFACE_WGSL: &str = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let stripe = select(0.15, 0.92, fract(in.uv.x * 8.0) > 0.5);
    return vec4<f32>(in.uv.x * stripe, in.uv.y, 1.0 - in.uv.x * 0.6, 1.0);
}
"#;
    // Non-opaque translucent surface shader (alpha = 0.5) to test colored background bleed fallback.
    const SEMI_OPAQUE_SURFACE_WGSL: &str = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let a = 0.5;
    return vec4<f32>(0.1 * a, 0.3 * a, 0.9 * a, a);
}
"#;
    // ShaderEffect (lens-style color tint) that preserves edge contrast.
    const LENS_EFFECT_WGSL: &str = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let c = textureSample(nux_layer, nux_sampler, in.uv);
    return vec4<f32>(c.b, c.r, c.g, c.a);
}
"#;
    // Opaque <scene3d> with high-contrast lit sphere/box over an opaque sky background.
    const OPAQUE_SCENE3D_LUAU: &str = r#"
return function(scene)
    scene:setBackground(Color.rgb(42, 118, 210))
    scene.camera:setPosition(vector.create(0, 0, 3.0))
    scene.camera:lookAt(vector.create(0, 0, 0))
    scene:addLight({
        kind = "directional",
        direction = vector.create(-0.4, -0.5, -1.0),
        color = Color.rgb(255, 240, 200),
        intensity = 3.0,
    })
    scene:spawn(Mesh3D.box(1.4, 1.4, 0.2), {
        position = vector.create(-0.6, 0.3, 0),
        euler = vector.create(0.2, 0.3, 0.1),
        tint = Color.rgb(245, 90, 40),
    })
    scene:spawn(Mesh3D.box(1.2, 1.2, 0.2), {
        position = vector.create(0.7, -0.2, 0),
        euler = vector.create(-0.1, -0.25, 0.2),
        tint = Color.rgb(60, 235, 130),
    })
    return {}
end
"#;

    let grad_rstb = compile_hook_shader_asset(
        GRADIENT_SURFACE_WGSL,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect("compile gradient surface");
    let semi_rstb = compile_hook_shader_asset(
        SEMI_OPAQUE_SURFACE_WGSL,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect("compile semi-opaque surface");
    let lens_rstb = compile_hook_shader_asset(
        LENS_EFFECT_WGSL,
        ShaderHookKind::LayerEffect,
        ShaderGeometryKind::Quad,
    )
    .expect("compile lens effect");

    let s3d_script = compile_enveloped_luau(OPAQUE_SCENE3D_LUAU);

    const CANVAS_W: u32 = 256;
    const CANVAS_H: u32 = 192;

    let max_pixel_diff =
        |a: &[u8], a_stride: usize, b: &[u8], b_stride: usize| -> (u8, usize, usize) {
            let mut max_d = 0u8;
            let mut max_x = 0usize;
            let mut max_y = 0usize;
            for y in 0..CANVAS_H as usize {
                for x in 0..CANVAS_W as usize {
                    let ao = y * a_stride + x * 4;
                    let bo = y * b_stride + x * 4;
                    for c in 0..4 {
                        let d = a[ao + c].abs_diff(b[bo + c]);
                        if d > max_d {
                            max_d = d;
                            max_x = x;
                            max_y = y;
                        }
                    }
                }
            }
            (max_d, max_x, max_y)
        };

    let make_player = |logical_w: f32,
                       logical_h: f32,
                       px_w: u32,
                       px_h: u32|
     -> (
        *mut NuxRenderer,
        *mut NuxFile,
        *mut NuxArtboardInstance,
        *mut NuxPlayer,
    ) {
        let r = renderer(px_w, px_h);
        let mut file = ptr::null_mut();
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_file_new_empty_metal(r, logical_w, logical_h, &raw mut file, &raw mut result)
            },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };
        for (name, bytes) in [
            ("shaders/grad.wgsl", grad_rstb.as_slice()),
            ("shaders/semi.wgsl", semi_rstb.as_slice()),
            ("shaders/lens.wgsl", lens_rstb.as_slice()),
        ] {
            let view = NuxStringView {
                data: name.as_ptr().cast(),
                len: name.len(),
            };
            assert_eq!(
                unsafe {
                    nux_file_register_shader_with_trusted_native_shaders(
                        file,
                        view,
                        bytes.as_ptr(),
                        bytes.len(),
                    )
                },
                NuxStatus::Ok
            );
        }
        let s3d_name = "scripts/opaque_scene3d.luau";
        let s3d_view = NuxStringView {
            data: s3d_name.as_ptr().cast(),
            len: s3d_name.len(),
        };
        assert_eq!(
            unsafe {
                nux_file_register_script(
                    file,
                    s3d_view,
                    s3d_script.as_ptr(),
                    s3d_script.len(),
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
            unsafe { nux_player_layout_size_set(player, logical_w, logical_h) },
            NuxStatus::Ok
        );
        (r, file, artboard, player)
    };

    let free_player =
        |r: *mut NuxRenderer,
         f: *mut NuxFile,
         ab: *mut NuxArtboardInstance,
         p: *mut NuxPlayer| {
            assert_eq!(unsafe { nux_player_free(p) }, NuxStatus::Ok);
            assert_eq!(unsafe { nux_artboard_instance_free(ab) }, NuxStatus::Ok);
            assert_eq!(unsafe { nux_file_free(f) }, NuxStatus::Ok);
            assert_eq!(unsafe { nux_renderer_free(r) }, NuxStatus::Ok);
        };

    let add_box = |b: &mut WireCommandBuffer,
                   id: u64,
                   parent: WireObjectRef,
                   after: Option<WireObjectRef>,
                   x: f32,
                   y: f32,
                   w: f32,
                   h: f32,
                   color: Option<u32>,
                   blur: Option<f32>| {
        b.create(id, LAYOUT_COMPONENT, Some(parent), after)
            .create(id + 1, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(id)), None)
            .set_unsigned(WireObjectRef::Id(id + 1), DISPLAY, 1)
            .set_unsigned(WireObjectRef::Id(id + 1), POSITION, 2)
            .set_unsigned(WireObjectRef::Id(id + 1), INSET_LEFT_KIND, 1)
            .set_number(WireObjectRef::Id(id + 1), INSET_LEFT_KIND + 1, x)
            .set_unsigned(WireObjectRef::Id(id + 1), INSET_TOP_KIND, 1)
            .set_number(WireObjectRef::Id(id + 1), INSET_TOP_KIND + 1, y)
            .set_unsigned(WireObjectRef::Id(id + 1), WIDTH_KIND, 1)
            .set_number(WireObjectRef::Id(id + 1), WIDTH_KIND + 1, w)
            .set_unsigned(WireObjectRef::Id(id + 1), HEIGHT_KIND, 1)
            .set_number(WireObjectRef::Id(id + 1), HEIGHT_KIND + 1, h);
        if let Some(c) = color {
            b.create(id + 2, FILL, Some(WireObjectRef::Id(id)), None)
                .create(id + 3, SOLID_COLOR, Some(WireObjectRef::Id(id + 2)), None)
                .set_color(WireObjectRef::Id(id + 3), SOLID_COLOR_VALUE, c);
        }
        if let Some(blur_pt) = blur {
            b.create(id + 4, TYPE_BOX_FILTER, Some(WireObjectRef::Id(id)), None)
                .set_number(WireObjectRef::Id(id + 4), PROP_BACKDROP_BLUR, blur_pt);
        }
    };

    let add_wrapper_btn = |b: &mut WireCommandBuffer,
                           wrap_id: u64,
                           btn_id: u64,
                           after: Option<WireObjectRef>,
                           x: f32,
                           y: f32,
                           blur: f32| {
        add_box(
            b,
            wrap_id,
            WireObjectRef::Loaded(0),
            after,
            0.0,
            0.0,
            CANVAS_W as f32,
            CANVAS_H as f32,
            None,
            None,
        );
        b.set_unsigned(WireObjectRef::Id(wrap_id + 1), Z_INDEX_KIND, 1)
            .set_number(WireObjectRef::Id(wrap_id + 1), Z_INDEX, 1.0);
        add_box(
            b,
            btn_id,
            WireObjectRef::Id(wrap_id),
            None,
            x,
            y,
            44.0,
            44.0,
            Some(0x38FF_FFFF),
            Some(blur),
        );
    };

    autoreleasepool(|_| {
        // --- Case 1: Fullscreen <shader> + two 44x44 blur(8px) corner buttons in separate empty
        //     layout wrappers vs forced-SceneTex reference (0x0000_0000 no-op fill behind shader).
        let build_shader_scene = |force_scenetex: bool| -> Vec<u8> {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            let mut prev = None;
            if force_scenetex {
                add_box(
                    &mut b,
                    5,
                    WireObjectRef::Loaded(0),
                    None,
                    0.0,
                    0.0,
                    CANVAS_W as f32,
                    CANVAS_H as f32,
                    Some(0x0000_0000),
                    None,
                );
                prev = Some(WireObjectRef::Id(5));
            }
            add_box(
                &mut b,
                10,
                WireObjectRef::Loaded(0),
                prev,
                0.0,
                0.0,
                CANVAS_W as f32,
                CANVAS_H as f32,
                None,
                None,
            );
            b.create(15, TYPE_SHADER_DRAWABLE, Some(WireObjectRef::Id(10)), None)
                .set_asset(
                    WireObjectRef::Id(15),
                    PROP_SHADER_DRAWABLE_ASSET_ID,
                    "shaders/grad.wgsl",
                );
            add_wrapper_btn(&mut b, 20, 30, Some(WireObjectRef::Id(10)), 12.0, 12.0, 8.0);
            add_wrapper_btn(&mut b, 40, 50, Some(WireObjectRef::Id(20)), 196.0, 132.0, 8.0);
            b.finish()
        };
        let (r_dir, f_dir, ab_dir, p_dir) =
            make_player(CANVAS_W as f32, CANVAS_H as f32, CANVAS_W, CANVAS_H);
        apply_nxcb_batch(p_dir, build_shader_scene(false));
        let (dir_px, dir_stride) =
            render_rect_layout_scale_readback(r_dir, p_dir, CANVAS_W, CANVAS_H, 1.0);
        let (r_ref, f_ref, ab_ref, p_ref) =
            make_player(CANVAS_W as f32, CANVAS_H as f32, CANVAS_W, CANVAS_H);
        apply_nxcb_batch(p_ref, build_shader_scene(true));
        let (ref_px, ref_stride) =
            render_rect_layout_scale_readback(r_ref, p_ref, CANVAS_W, CANVAS_H, 1.0);
        let (diff, dx, dy) = max_pixel_diff(&dir_px, dir_stride, &ref_px, ref_stride);
        // Rive applies `DitherMode::interleavedGradientNoise` (+/- 1 LSB) on every
        // canvas render pass, so the `SceneTex` reference incurs 2 extra Rive passes
        // (`producer -> SceneTex` and `SceneTex -> Screen`) vs direct ORE elision.
        assert!(
            diff <= 2,
            "direct ORE <shader> backdrop diverged from SceneTex reference: max_diff={diff} at ({dx},{dy})"
        );
        free_player(r_dir, f_dir, ab_dir, p_dir);
        free_player(r_ref, f_ref, ab_ref, p_ref);

        // --- Case 2: Fullscreen <shader-effect> (`lens.wgsl`) wrapping <shader> + two 44x44
        //     blur(8px) buttons in separate empty layout wrappers vs forced-SceneTex reference.
        let build_effect_scene = |force_scenetex: bool| -> Vec<u8> {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            let mut prev = None;
            if force_scenetex {
                add_box(
                    &mut b,
                    5,
                    WireObjectRef::Loaded(0),
                    None,
                    0.0,
                    0.0,
                    CANVAS_W as f32,
                    CANVAS_H as f32,
                    Some(0x0000_0000),
                    None,
                );
                prev = Some(WireObjectRef::Id(5));
            }
            add_box(
                &mut b,
                10,
                WireObjectRef::Loaded(0),
                prev,
                0.0,
                0.0,
                CANVAS_W as f32,
                CANVAS_H as f32,
                None,
                None,
            );
            b.create(15, TYPE_SHADER_EFFECT, Some(WireObjectRef::Id(10)), None)
                .set_asset(
                    WireObjectRef::Id(15),
                    PROP_SHADER_EFFECT_ASSET_ID,
                    "shaders/lens.wgsl",
                );
            add_box(
                &mut b,
                16,
                WireObjectRef::Id(10),
                None,
                0.0,
                0.0,
                CANVAS_W as f32,
                CANVAS_H as f32,
                None,
                None,
            );
            b.create(19, TYPE_SHADER_DRAWABLE, Some(WireObjectRef::Id(16)), None)
                .set_asset(
                    WireObjectRef::Id(19),
                    PROP_SHADER_DRAWABLE_ASSET_ID,
                    "shaders/grad.wgsl",
                );
            add_wrapper_btn(&mut b, 20, 30, Some(WireObjectRef::Id(10)), 12.0, 12.0, 8.0);
            add_wrapper_btn(&mut b, 40, 50, Some(WireObjectRef::Id(20)), 196.0, 132.0, 8.0);
            b.finish()
        };
        let (r_dir, f_dir, ab_dir, p_dir) =
            make_player(CANVAS_W as f32, CANVAS_H as f32, CANVAS_W, CANVAS_H);
        apply_nxcb_batch(p_dir, build_effect_scene(false));
        let (dir_px, dir_stride) =
            render_rect_layout_scale_readback(r_dir, p_dir, CANVAS_W, CANVAS_H, 1.0);
        let (r_ref, f_ref, ab_ref, p_ref) =
            make_player(CANVAS_W as f32, CANVAS_H as f32, CANVAS_W, CANVAS_H);
        apply_nxcb_batch(p_ref, build_effect_scene(true));
        let (ref_px, ref_stride) =
            render_rect_layout_scale_readback(r_ref, p_ref, CANVAS_W, CANVAS_H, 1.0);
        let (diff, dx, dy) = max_pixel_diff(&dir_px, dir_stride, &ref_px, ref_stride);
        assert!(
            diff <= 2,
            "direct ORE <shader-effect> backdrop diverged from SceneTex reference: max_diff={diff} at ({dx},{dy})"
        );
        free_player(r_dir, f_dir, ab_dir, p_dir);
        free_player(r_ref, f_ref, ab_ref, p_ref);

        // --- Case 3: Fullscreen opaque <scene3d> OVER a colored background + two 44x44 blur(8px)
        //     buttons vs forced-SceneTex reference (0x0000_0000 overlay after <scene3d>).
        let build_scene3d_case = |force_scenetex: bool| -> Vec<u8> {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            // Red background underneath opaque <scene3d> (occluded by opaque <scene3d>!).
            add_box(
                &mut b,
                1,
                WireObjectRef::Loaded(0),
                None,
                0.0,
                0.0,
                CANVAS_W as f32,
                CANVAS_H as f32,
                Some(0xFFFF_0000),
                None,
            );
            add_box(
                &mut b,
                10,
                WireObjectRef::Loaded(0),
                Some(WireObjectRef::Id(1)),
                0.0,
                0.0,
                CANVAS_W as f32,
                CANVAS_H as f32,
                None,
                None,
            );
            b.create(15, TYPE_SCENE3D, Some(WireObjectRef::Id(10)), None)
                .set_asset(
                    WireObjectRef::Id(15),
                    PROP_SCENE3D_SCRIPT_ASSET_ID,
                    "scripts/opaque_scene3d.luau",
                );
            let mut prev = Some(WireObjectRef::Id(10));
            if force_scenetex {
                add_box(
                    &mut b,
                    16,
                    WireObjectRef::Loaded(0),
                    prev,
                    0.0,
                    0.0,
                    CANVAS_W as f32,
                    CANVAS_H as f32,
                    Some(0x0000_0000),
                    None,
                );
                prev = Some(WireObjectRef::Id(16));
            }
            add_wrapper_btn(&mut b, 20, 30, prev, 16.0, 16.0, 8.0);
            add_wrapper_btn(&mut b, 40, 50, Some(WireObjectRef::Id(20)), 192.0, 128.0, 8.0);
            b.finish()
        };
        let (r_dir, f_dir, ab_dir, p_dir) =
            make_player(CANVAS_W as f32, CANVAS_H as f32, CANVAS_W, CANVAS_H);
        apply_nxcb_batch(p_dir, build_scene3d_case(false));
        let (dir_px, dir_stride) =
            render_rect_layout_scale_readback(r_dir, p_dir, CANVAS_W, CANVAS_H, 1.0);
        let (r_ref, f_ref, ab_ref, p_ref) =
            make_player(CANVAS_W as f32, CANVAS_H as f32, CANVAS_W, CANVAS_H);
        apply_nxcb_batch(p_ref, build_scene3d_case(true));
        let (ref_px, ref_stride) =
            render_rect_layout_scale_readback(r_ref, p_ref, CANVAS_W, CANVAS_H, 1.0);
        let (diff, dx, dy) = max_pixel_diff(&dir_px, dir_stride, &ref_px, ref_stride);
        assert!(
            diff <= 2,
            "direct ORE opaque <scene3d> backdrop diverged from SceneTex reference: max_diff={diff} at ({dx},{dy})"
        );
        free_player(r_dir, f_dir, ab_dir, p_dir);
        free_player(r_ref, f_ref, ab_ref, p_ref);

        // --- Case 4: Bucketed capacity reuse on retained ShaderNodeRole::Effect sampled directly
        //     by backdrop-filter right at the active boundary (0px from bright yellow spare capacity).
        let build_bucketed_effect_scene = |eff_w: f32, eff_h: f32, fill_color: u32, force_scenetex: bool| -> Vec<u8> {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            let mut prev = None;
            if force_scenetex {
                add_box(
                    &mut b,
                    5,
                    WireObjectRef::Loaded(0),
                    None,
                    0.0,
                    0.0,
                    CANVAS_W as f32,
                    CANVAS_H as f32,
                    Some(0x0000_0000),
                    None,
                );
                prev = Some(WireObjectRef::Id(5));
            }
            add_box(
                &mut b,
                10,
                WireObjectRef::Loaded(0),
                prev,
                0.0,
                0.0,
                eff_w,
                eff_h,
                Some(fill_color),
                None,
            );
            b.create(15, TYPE_SHADER_EFFECT, Some(WireObjectRef::Id(10)), None)
                .set_asset(
                    WireObjectRef::Id(15),
                    PROP_SHADER_EFFECT_ASSET_ID,
                    "shaders/lens.wgsl",
                );
            // Glass button at (126, 86, 44, 44) with blur(4px) -> halo=6px -> right edge = 176..180!
            add_box(
                &mut b,
                30,
                WireObjectRef::Loaded(0),
                Some(WireObjectRef::Id(10)),
                126.0,
                86.0,
                44.0,
                44.0,
                Some(0x28FF_FFFF),
                Some(4.0),
            );
            b.finish()
        };
        let (r_bk, f_bk, ab_bk, p_bk) =
            make_player(CANVAS_W as f32, CANVAS_H as f32, CANVAS_W, CANVAS_H);
        // Frame 0: render at 256x192 with bright neon yellow (0xFFFF_FF00) so spare capacity holds yellow.
        apply_nxcb_batch(
            p_bk,
            build_bucketed_effect_scene(CANVAS_W as f32, CANVAS_H as f32, 0xFFFF_FF00, false),
        );
        let _ = render_rect_layout_scale_readback(r_bk, p_bk, CANVAS_W, CANVAS_H, 1.0);
        // Frame 1: shrink ShaderEffect to 180x140 (still backed by 256x192 bucketed texture!) and switch fill to dark blue.
        let mut b_shrink = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b_shrink
            .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, 180.0)
            .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, 140.0)
            .set_color(WireObjectRef::Id(13), SOLID_COLOR_VALUE, 0xFF10_2080);
        apply_nxcb_batch(p_bk, b_shrink.finish());
        let (bk_px, bk_stride) =
            render_rect_layout_scale_readback(r_bk, p_bk, CANVAS_W, CANVAS_H, 1.0);

        let (r_ref, f_ref, ab_ref, p_ref) =
            make_player(CANVAS_W as f32, CANVAS_H as f32, CANVAS_W, CANVAS_H);
        apply_nxcb_batch(p_ref, build_bucketed_effect_scene(180.0, 140.0, 0xFF10_2080, true));
        let (ref_px, ref_stride) =
            render_rect_layout_scale_readback(r_ref, p_ref, CANVAS_W, CANVAS_H, 1.0);
        let (diff, dx, dy) = max_pixel_diff(&bk_px, bk_stride, &ref_px, ref_stride);
        assert!(
            diff <= 1,
            "bucketed retained ShaderEffect sampled directly by backdrop-filter leaked spare capacity: max_diff={diff} at ({dx},{dy})"
        );
        free_player(r_bk, f_bk, ab_bk, p_bk);
        free_player(r_ref, f_ref, ab_ref, p_ref);

        // --- Case 5: Negative / fallback live Metal visual correctness checks ---
        // (a) Non-opaque <shader> (alpha=0.5) over bright red background behind it: red MUST show through!
        {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            add_box(
                &mut b,
                1,
                WireObjectRef::Loaded(0),
                None,
                0.0,
                0.0,
                CANVAS_W as f32,
                CANVAS_H as f32,
                Some(0xFFFF_0000),
                None,
            );
            add_box(
                &mut b,
                10,
                WireObjectRef::Loaded(0),
                Some(WireObjectRef::Id(1)),
                0.0,
                0.0,
                CANVAS_W as f32,
                CANVAS_H as f32,
                None,
                None,
            );
            b.create(15, TYPE_SHADER_DRAWABLE, Some(WireObjectRef::Id(10)), None)
                .set_asset(
                    WireObjectRef::Id(15),
                    PROP_SHADER_DRAWABLE_ASSET_ID,
                    "shaders/semi.wgsl",
                );
            add_box(
                &mut b,
                30,
                WireObjectRef::Loaded(0),
                Some(WireObjectRef::Id(10)),
                100.0,
                70.0,
                44.0,
                44.0,
                None,
                Some(8.0),
            );
            let (r, f, ab, p) = make_player(CANVAS_W as f32, CANVAS_H as f32, CANVAS_W, CANVAS_H);
            apply_nxcb_batch(p, b.finish());
            let (px, stride) = render_rect_layout_scale_readback(r, p, CANVAS_W, CANVAS_H, 1.0);
            let center = {
                let o = 92 * stride + 122 * 4;
                [px[o], px[o + 1], px[o + 2], px[o + 3]] // BGRA
            };
            // SrcOver of RGB(25, 76, 230, a=0.5) over red(255, 0, 0): R ≈ 140, G ≈ 38, B ≈ 115
            assert!(
                center[2] > 120 && center[0] > 95,
                "non-opaque shader over red bg must fall back to SceneTex so red bleeds through glass: BGRA={center:?}"
            );
            free_player(r, f, ab, p);
        }

        // (b) Semi-transparent bright green badge overlapping blur halo of glass button over shader:
        //     green MUST bleed into the blurred glass button!
        {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            add_box(
                &mut b,
                10,
                WireObjectRef::Loaded(0),
                None,
                0.0,
                0.0,
                CANVAS_W as f32,
                CANVAS_H as f32,
                None,
                None,
            );
            b.create(15, TYPE_SHADER_DRAWABLE, Some(WireObjectRef::Id(10)), None)
                .set_asset(
                    WireObjectRef::Id(15),
                    PROP_SHADER_DRAWABLE_ASSET_ID,
                    "shaders/semi.wgsl",
                );
            add_box(
                &mut b,
                20,
                WireObjectRef::Loaded(0),
                Some(WireObjectRef::Id(10)),
                100.0,
                70.0,
                22.0,
                44.0,
                Some(0xC000_FF00),
                None,
            );
            add_box(
                &mut b,
                30,
                WireObjectRef::Loaded(0),
                Some(WireObjectRef::Id(20)),
                100.0,
                70.0,
                44.0,
                44.0,
                None,
                Some(8.0),
            );
            let (r, f, ab, p) = make_player(CANVAS_W as f32, CANVAS_H as f32, CANVAS_W, CANVAS_H);
            apply_nxcb_batch(p, b.finish());
            let (px, stride) = render_rect_layout_scale_readback(r, p, CANVAS_W, CANVAS_H, 1.0);
            let inside = {
                let o = 92 * stride + 114 * 4;
                [px[o], px[o + 1], px[o + 2], px[o + 3]] // BGRA
            };
            assert!(
                inside[1] > 120,
                "overlapping green badge must fall back to SceneTex and appear in blurred glass: BGRA={inside:?}"
            );
            free_player(r, f, ab, p);
        }

        // (c) Clipped shader smaller than blur ROI over solid red background: red MUST bleed into blur!
        {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            add_box(
                &mut b,
                1,
                WireObjectRef::Loaded(0),
                None,
                0.0,
                0.0,
                CANVAS_W as f32,
                CANVAS_H as f32,
                Some(0xFFFF_0000),
                None,
            );
            add_box(
                &mut b,
                10,
                WireObjectRef::Loaded(0),
                Some(WireObjectRef::Id(1)),
                0.0,
                0.0,
                120.0,
                CANVAS_H as f32,
                None,
                None,
            );
            b.set_unsigned(WireObjectRef::Id(11), OVERFLOW_X, 2)
                .set_unsigned(WireObjectRef::Id(11), OVERFLOW_Y, 2);
            add_box(
                &mut b,
                16,
                WireObjectRef::Id(10),
                None,
                0.0,
                0.0,
                CANVAS_W as f32,
                CANVAS_H as f32,
                None,
                None,
            );
            b.create(19, TYPE_SHADER_DRAWABLE, Some(WireObjectRef::Id(16)), None)
                .set_asset(
                    WireObjectRef::Id(19),
                    PROP_SHADER_DRAWABLE_ASSET_ID,
                    "shaders/grad.wgsl",
                );
            add_box(
                &mut b,
                30,
                WireObjectRef::Loaded(0),
                Some(WireObjectRef::Id(10)),
                100.0,
                70.0,
                44.0,
                44.0,
                None,
                Some(8.0),
            );
            let (r, f, ab, p) = make_player(CANVAS_W as f32, CANVAS_H as f32, CANVAS_W, CANVAS_H);
            apply_nxcb_batch(p, b.finish());
            let (px, stride) = render_rect_layout_scale_readback(r, p, CANVAS_W, CANVAS_H, 1.0);
            let right_inside = {
                let o = 92 * stride + 136 * 4;
                [px[o], px[o + 1], px[o + 2], px[o + 3]] // BGRA
            };
            assert!(
                right_inside[2] > 180,
                "clipped shader smaller than blur ROI must fall back to SceneTex so outside red bleeds in: BGRA={right_inside:?}"
            );
            free_player(r, f, ab, p);
        }

        // (d) Rotated shader behind glass button: falls back cleanly without distortion or Metal errors.
        {
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            add_box(
                &mut b,
                10,
                WireObjectRef::Loaded(0),
                None,
                0.0,
                0.0,
                CANVAS_W as f32,
                CANVAS_H as f32,
                None,
                None,
            );
            b.set_number(WireObjectRef::Id(10), PROP_ROTATION, 0.35);
            b.create(15, TYPE_SHADER_DRAWABLE, Some(WireObjectRef::Id(10)), None)
                .set_asset(
                    WireObjectRef::Id(15),
                    PROP_SHADER_DRAWABLE_ASSET_ID,
                    "shaders/grad.wgsl",
                );
            add_box(
                &mut b,
                30,
                WireObjectRef::Loaded(0),
                Some(WireObjectRef::Id(10)),
                90.0,
                70.0,
                44.0,
                44.0,
                Some(0x28FF_FFFF),
                Some(8.0),
            );
            let (r, f, ab, p) = make_player(CANVAS_W as f32, CANVAS_H as f32, CANVAS_W, CANVAS_H);
            apply_nxcb_batch(p, b.finish());
            let (px, stride) = render_rect_layout_scale_readback(r, p, CANVAS_W, CANVAS_H, 1.0);
            let center = {
                let o = 92 * stride + 112 * 4;
                [px[o], px[o + 1], px[o + 2], px[o + 3]]
            };
            assert!(
                center[3] > 200,
                "rotated shader fallback must render visible blurred pixels: BGRA={center:?}"
            );
            free_player(r, f, ab, p);
        }

        // (e) Subtle scale drift (1.00095 on 256px shader) + right-side blur(0.5px) button:
        //     must fall back to SceneTex with zero subpixel drift vs forced-SceneTex reference!
        {
            const PROP_SCALE_X: u16 = 16;
            let build_drift_case = |force_scenetex: bool| -> Vec<u8> {
                let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
                let mut prev = None;
                if force_scenetex {
                    add_box(
                        &mut b,
                        5,
                        WireObjectRef::Loaded(0),
                        None,
                        0.0,
                        0.0,
                        CANVAS_W as f32,
                        CANVAS_H as f32,
                        Some(0x0000_0000),
                        None,
                    );
                    prev = Some(WireObjectRef::Id(5));
                }
                add_box(
                    &mut b,
                    10,
                    WireObjectRef::Loaded(0),
                    prev,
                    0.0,
                    0.0,
                    CANVAS_W as f32,
                    CANVAS_H as f32,
                    None,
                    None,
                );
                b.set_number(WireObjectRef::Id(10), PROP_SCALE_X, 1.00095);
                b.create(15, TYPE_SHADER_DRAWABLE, Some(WireObjectRef::Id(10)), None)
                    .set_asset(
                        WireObjectRef::Id(15),
                        PROP_SHADER_DRAWABLE_ASSET_ID,
                        "shaders/grad.wgsl",
                    );
                add_box(
                    &mut b,
                    30,
                    WireObjectRef::Loaded(0),
                    Some(WireObjectRef::Id(10)),
                    200.0,
                    60.0,
                    44.0,
                    44.0,
                    None,
                    Some(0.5),
                );
                b.finish()
            };
            let (r_a, f_a, ab_a, p_a) =
                make_player(CANVAS_W as f32, CANVAS_H as f32, CANVAS_W, CANVAS_H);
            apply_nxcb_batch(p_a, build_drift_case(false));
            let (px_a, stride_a) =
                render_rect_layout_scale_readback(r_a, p_a, CANVAS_W, CANVAS_H, 1.0);
            let (r_b, f_b, ab_b, p_b) =
                make_player(CANVAS_W as f32, CANVAS_H as f32, CANVAS_W, CANVAS_H);
            apply_nxcb_batch(p_b, build_drift_case(true));
            let (px_b, stride_b) =
                render_rect_layout_scale_readback(r_b, p_b, CANVAS_W, CANVAS_H, 1.0);
            let (diff, dx, dy) = max_pixel_diff(&px_a, stride_a, &px_b, stride_b);
            assert!(
                diff <= 2,
                "scaled shader (1.00095) diverged from SceneTex reference: max_diff={diff} at ({dx},{dy})"
            );
            free_player(r_a, f_a, ab_a, p_a);
            free_player(r_b, f_b, ab_b, p_b);
        }

        // (f) Smaller logical artboard (220x160) inside larger Metal surface (256x192, FIT_NONE)
        //     with overflowing 256x192 shader: direct ORE path must preserve [0..220, 0..160] root clip!
        {
            let render_fit_none_readback = |renderer_handle: *mut NuxRenderer,
                                            player_handle: *mut NuxPlayer|
             -> (Vec<u8>, usize) {
                let surface = readable_layer(renderer_handle, CANVAS_W, CANVAS_H);
                let drawable = surface.nextDrawable().expect("drawable");
                let device = surface.device().expect("device");
                let stride = ((CANVAS_W as usize * 4) + 255) & !255;
                let length = stride * CANVAS_H as usize;
                let buffer = device
                    .newBufferWithLength_options(length, MTLResourceOptions::StorageModeShared)
                    .expect("shared buffer");
                let mut req = operation(
                    NUX_METAL_DRAWABLE_STATE_AVAILABLE,
                    Retained::as_ptr(&drawable).cast_mut().cast(),
                );
                req.clear_color = 0xFF00_0000;
                req.fit = NUX_RENDERER_FIT_NONE;
                req.readback_buffer = Retained::as_ptr(&buffer).cast_mut().cast();
                req.readback_bytes_per_row = stride;
                let outcome =
                    unsafe { render(renderer_handle, player_handle, req, NuxStatus::Ok) };
                assert_eq!(outcome.disposition, NUX_RENDERER_DISPOSITION_PRESENTED);
                let pixels = unsafe {
                    std::slice::from_raw_parts(buffer.contents().as_ptr().cast::<u8>(), length)
                }
                .to_vec();
                (pixels, stride)
            };
            let build_clip_case = |force_scenetex: bool| -> Vec<u8> {
                let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
                let mut prev = None;
                if force_scenetex {
                    add_box(
                        &mut b,
                        5,
                        WireObjectRef::Loaded(0),
                        None,
                        0.0,
                        0.0,
                        220.0,
                        160.0,
                        Some(0x0000_0000),
                        None,
                    );
                    prev = Some(WireObjectRef::Id(5));
                }
                add_box(
                    &mut b,
                    10,
                    WireObjectRef::Loaded(0),
                    prev,
                    0.0,
                    0.0,
                    CANVAS_W as f32,
                    CANVAS_H as f32,
                    None,
                    None,
                );
                b.create(15, TYPE_SHADER_DRAWABLE, Some(WireObjectRef::Id(10)), None)
                    .set_asset(
                        WireObjectRef::Id(15),
                        PROP_SHADER_DRAWABLE_ASSET_ID,
                        "shaders/grad.wgsl",
                    );
                add_box(
                    &mut b,
                    30,
                    WireObjectRef::Loaded(0),
                    Some(WireObjectRef::Id(10)),
                    40.0,
                    40.0,
                    44.0,
                    44.0,
                    Some(0x38FF_FFFF),
                    Some(4.0),
                );
                b.finish()
            };
            let (r_a, f_a, ab_a, p_a) = make_player(220.0, 160.0, CANVAS_W, CANVAS_H);
            apply_nxcb_batch(p_a, build_clip_case(false));
            let (px_a, stride_a) = render_fit_none_readback(r_a, p_a);
            let (r_b, f_b, ab_b, p_b) = make_player(220.0, 160.0, CANVAS_W, CANVAS_H);
            apply_nxcb_batch(p_b, build_clip_case(true));
            let (px_b, stride_b) = render_fit_none_readback(r_b, p_b);
            let (diff, dx, dy) = max_pixel_diff(&px_a, stride_a, &px_b, stride_b);
            assert!(
                diff <= 2,
                "direct ORE path must preserve root [0..220, 0..160] viewport clip: max_diff={diff} at ({dx},{dy})"
            );
            // Verify outside-artboard pixel (240, 180) remains opaque black clear color!
            let outside = {
                let o = 180 * stride_a + 240 * 4;
                [px_a[o], px_a[o + 1], px_a[o + 2], px_a[o + 3]]
            };
            assert_eq!(
                outside,
                [0, 0, 0, 255],
                "pixels outside [0..220, 0..160] logical root must remain clipped to host clear"
            );
            free_player(r_a, f_a, ab_a, p_a);
            free_player(r_b, f_b, ab_b, p_b);
        }

        // (g) Root-level BlendMode::Multiply white box over transparent region outside partial shader
        //     on opaque-black cleared Metal surface: must fall back to SceneTex so white stays white!
        {
            const PROP_PAINT_BLEND_MODE: u16 = 747;
            let build_multiply_case = |force_scenetex: bool| -> Vec<u8> {
                let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
                let mut prev = None;
                if force_scenetex {
                    add_box(
                        &mut b,
                        5,
                        WireObjectRef::Loaded(0),
                        None,
                        0.0,
                        0.0,
                        CANVAS_W as f32,
                        CANVAS_H as f32,
                        Some(0x0000_0000),
                        None,
                    );
                    prev = Some(WireObjectRef::Id(5));
                }
                add_box(
                    &mut b,
                    10,
                    WireObjectRef::Loaded(0),
                    prev,
                    0.0,
                    0.0,
                    140.0,
                    CANVAS_H as f32,
                    None,
                    None,
                );
                b.create(15, TYPE_SHADER_DRAWABLE, Some(WireObjectRef::Id(10)), None)
                    .set_asset(
                        WireObjectRef::Id(15),
                        PROP_SHADER_DRAWABLE_ASSET_ID,
                        "shaders/grad.wgsl",
                    );
                // White Multiply box in transparent area outside partial shader (x=170..230).
                add_box(
                    &mut b,
                    20,
                    WireObjectRef::Loaded(0),
                    Some(WireObjectRef::Id(10)),
                    170.0,
                    40.0,
                    60.0,
                    60.0,
                    Some(0xFFFF_FFFF),
                    None,
                );
                b.set_unsigned(WireObjectRef::Id(22), PROP_PAINT_BLEND_MODE, 22); // Multiply
                add_box(
                    &mut b,
                    30,
                    WireObjectRef::Loaded(0),
                    Some(WireObjectRef::Id(20)),
                    20.0,
                    40.0,
                    44.0,
                    44.0,
                    Some(0x38FF_FFFF),
                    Some(4.0),
                );
                b.finish()
            };
            let (r_a, f_a, ab_a, p_a) =
                make_player(CANVAS_W as f32, CANVAS_H as f32, CANVAS_W, CANVAS_H);
            apply_nxcb_batch(p_a, build_multiply_case(false));
            let (px_a, stride_a) =
                render_rect_layout_scale_readback(r_a, p_a, CANVAS_W, CANVAS_H, 1.0);
            let (r_b, f_b, ab_b, p_b) =
                make_player(CANVAS_W as f32, CANVAS_H as f32, CANVAS_W, CANVAS_H);
            apply_nxcb_batch(p_b, build_multiply_case(true));
            let (px_b, stride_b) =
                render_rect_layout_scale_readback(r_b, p_b, CANVAS_W, CANVAS_H, 1.0);
            let (diff, dx, dy) = max_pixel_diff(&px_a, stride_a, &px_b, stride_b);
            assert!(
                diff <= 2,
                "root Multiply blend mode must preserve SceneTex transparent isolation: max_diff={diff} at ({dx},{dy})"
            );
            let mul_px = {
                let o = 70 * stride_a + 200 * 4;
                [px_a[o], px_a[o + 1], px_a[o + 2], px_a[o + 3]]
            };
            assert!(
                mul_px[0] > 250 && mul_px[1] > 250 && mul_px[2] > 250,
                "white Multiply box over transparent root must stay white (not multiply with black clear): BGRA={mul_px:?}"
            );
            free_player(r_a, f_a, ab_a, p_a);
            free_player(r_b, f_b, ab_b, p_b);
        }

        // (h) Planned ShaderEffect failing at runtime (registered WGSL-only RSTB with no MSL
        //     variant) wraps a split green/magenta box + glass button centered on the seam:
        //     direct backdrop-filter MUST still blur the fallback unshaded capture!
        {
            use nux_render_api::shader_asset::{
                NUX_INTERFACE_SECTION, RSTB_MAGIC, RSTB_VERSION, WGSL_BINDING_MAP_TARGET,
                WGSL_SOURCE_TARGET,
            };
            use nux_render_api::{Material3dFlags, ShaderInterface, ShaderReadFlags, encode_shader_interface};

            let iface = ShaderInterface {
                hook_kind: nux_render_api::ShaderHookKind::LayerEffect,
                geometry: nux_render_api::ShaderGeometryKind::Quad,
                reads: ShaderReadFlags {
                    uses_layer: true,
                    ..ShaderReadFlags::default()
                },
                ubo_size: 0,
                fields: Vec::new(),
                textures: Vec::new(),
                passes: Vec::new(),
                material_flags: Material3dFlags::default(),
            };
            let nxif = encode_shader_interface(&iface).expect("encode NXIF");
            let wgsl_src = b"@vertex fn vs_main() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); } @fragment fn fs_main() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }";
            let mut wgsl_blob = vec![2u8];
            for (stage, name) in [(0u8, b"vs_main" as &[u8]), (1u8, b"fs_main" as &[u8])] {
                wgsl_blob.push(stage);
                wgsl_blob.extend_from_slice(&(name.len() as u16).to_le_bytes());
                wgsl_blob.extend_from_slice(name);
                wgsl_blob.extend_from_slice(&(name.len() as u16).to_le_bytes());
                wgsl_blob.extend_from_slice(name);
            }
            wgsl_blob.extend_from_slice(&(wgsl_src.len() as u32).to_le_bytes());
            wgsl_blob.extend_from_slice(wgsl_src);
            let bmap: Vec<u8> = vec![3, 2, 18, 0, 0, 0, 0, 0, 9, 0, 0, 0];
            let variants: &[(u8, &[u8])] = &[
                (WGSL_SOURCE_TARGET, &wgsl_blob),
                (WGSL_BINDING_MAP_TARGET, &bmap),
            ];
            let sections: &[(u8, &[u8])] = &[(NUX_INTERFACE_SECTION, &nxif)];
            let mut wgsl_only_rstb = vec![0x00u8];
            wgsl_only_rstb.extend_from_slice(&RSTB_MAGIC.to_le_bytes());
            wgsl_only_rstb.extend_from_slice(&RSTB_VERSION.to_le_bytes());
            wgsl_only_rstb.push(variants.len() as u8);
            wgsl_only_rstb.push(sections.len() as u8);
            let mut offset = 0u32;
            for &(target, blob) in variants {
                wgsl_only_rstb.push(target);
                wgsl_only_rstb.extend_from_slice(&offset.to_le_bytes());
                wgsl_only_rstb.extend_from_slice(&(blob.len() as u32).to_le_bytes());
                offset = offset.wrapping_add(blob.len() as u32);
            }
            for &(tag, payload) in sections {
                wgsl_only_rstb.push(tag);
                wgsl_only_rstb.extend_from_slice(&(payload.len() as u16).to_le_bytes());
                wgsl_only_rstb.extend_from_slice(payload);
            }
            for &(_, blob) in variants {
                wgsl_only_rstb.extend_from_slice(blob);
            }

            let (r, f, ab, p) = make_player(CANVAS_W as f32, CANVAS_H as f32, CANVAS_W, CANVAS_H);
            let bad_name = "shaders/wgsl_only_fail.wgsl";
            let bad_view = NuxStringView {
                data: bad_name.as_ptr().cast(),
                len: bad_name.len(),
            };
            assert_eq!(
                unsafe {
                    nux_file_register_shader_with_trusted_native_shaders(
                        f,
                        bad_view,
                        wgsl_only_rstb.as_ptr(),
                        wgsl_only_rstb.len(),
                    )
                },
                NuxStatus::Ok
            );
            let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
            // ShaderEffect container holding a green left half + magenta right half.
            add_box(
                &mut b,
                10,
                WireObjectRef::Loaded(0),
                None,
                0.0,
                0.0,
                CANVAS_W as f32,
                CANVAS_H as f32,
                None,
                None,
            );
            b.create(15, TYPE_SHADER_EFFECT, Some(WireObjectRef::Id(10)), None)
                .set_asset(
                    WireObjectRef::Id(15),
                    PROP_SHADER_EFFECT_ASSET_ID,
                    bad_name,
                );
            add_box(
                &mut b,
                16,
                WireObjectRef::Id(10),
                None,
                0.0,
                0.0,
                128.0,
                CANVAS_H as f32,
                Some(0xFF00_FF00),
                None,
            );
            add_box(
                &mut b,
                22,
                WireObjectRef::Id(10),
                Some(WireObjectRef::Id(16)),
                128.0,
                0.0,
                128.0,
                CANVAS_H as f32,
                Some(0xFFFF_00FF),
                None,
            );
            // Glass button straddling the x=128 green|magenta seam with blur(8px) and zero fill.
            add_box(
                &mut b,
                30,
                WireObjectRef::Loaded(0),
                Some(WireObjectRef::Id(10)),
                106.0,
                74.0,
                44.0,
                44.0,
                None,
                Some(8.0),
            );
            apply_nxcb_batch(p, b.finish());
            let (px, stride) = render_rect_layout_scale_readback(r, p, CANVAS_W, CANVAS_H, 1.0);
            // At (126, 96) — 2px left of the green/magenta seam inside the blur(8px) glass button —
            // blur MUST mix magenta's R/B channels into green (R > 60 && G > 100 && B > 60),
            // whereas unblurred fallback would be pure green [0, 255, 0, 255]!
            let seam_left = {
                let o = 96 * stride + 126 * 4;
                [px[o], px[o + 1], px[o + 2], px[o + 3]] // BGRA
            };
            assert!(
                seam_left[2] > 60 && seam_left[1] > 100 && seam_left[0] > 60,
                "failed ShaderEffect fallback must still blur unshaded capture across green/magenta seam: BGRA={seam_left:?}"
            );
            free_player(r, f, ab, p);
        }

        // (i) Odd-width CONTAIN_CENTER (256px artboard centered in 257px Metal surface => 0.5px
        //     horizontal offset): must retain SceneTex so pixel output matches forced-SceneTex!
        {
            const ODD_W: u32 = 257;
            let render_contain_odd = |renderer_handle: *mut NuxRenderer,
                                      player_handle: *mut NuxPlayer|
             -> (Vec<u8>, usize) {
                let surface = readable_layer(renderer_handle, ODD_W, CANVAS_H);
                let drawable = surface.nextDrawable().expect("drawable");
                let device = surface.device().expect("device");
                let stride = ((ODD_W as usize * 4) + 255) & !255;
                let length = stride * CANVAS_H as usize;
                let buffer = device
                    .newBufferWithLength_options(length, MTLResourceOptions::StorageModeShared)
                    .expect("shared buffer");
                let mut req = operation(
                    NUX_METAL_DRAWABLE_STATE_AVAILABLE,
                    Retained::as_ptr(&drawable).cast_mut().cast(),
                );
                req.clear_color = 0xFFFF_0000;
                req.fit = NUX_RENDERER_FIT_CONTAIN_CENTER;
                req.readback_buffer = Retained::as_ptr(&buffer).cast_mut().cast();
                req.readback_bytes_per_row = stride;
                let outcome =
                    unsafe { render(renderer_handle, player_handle, req, NuxStatus::Ok) };
                assert_eq!(outcome.disposition, NUX_RENDERER_DISPOSITION_PRESENTED);
                let pixels = unsafe {
                    std::slice::from_raw_parts(buffer.contents().as_ptr().cast::<u8>(), length)
                }
                .to_vec();
                (pixels, stride)
            };
            let build_odd_case = |force_scenetex: bool| -> Vec<u8> {
                let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
                let mut prev = None;
                if force_scenetex {
                    add_box(
                        &mut b,
                        5,
                        WireObjectRef::Loaded(0),
                        None,
                        0.0,
                        0.0,
                        CANVAS_W as f32,
                        CANVAS_H as f32,
                        Some(0x0000_0000),
                        None,
                    );
                    prev = Some(WireObjectRef::Id(5));
                }
                add_box(
                    &mut b,
                    10,
                    WireObjectRef::Loaded(0),
                    prev,
                    0.0,
                    0.0,
                    CANVAS_W as f32,
                    CANVAS_H as f32,
                    None,
                    None,
                );
                b.create(15, TYPE_SHADER_DRAWABLE, Some(WireObjectRef::Id(10)), None)
                    .set_asset(
                        WireObjectRef::Id(15),
                        PROP_SHADER_DRAWABLE_ASSET_ID,
                        "shaders/grad.wgsl",
                    );
                add_box(
                    &mut b,
                    30,
                    WireObjectRef::Loaded(0),
                    Some(WireObjectRef::Id(10)),
                    0.0,
                    40.0,
                    44.0,
                    44.0,
                    Some(0xFF00_FF00),
                    Some(4.0),
                );
                b.finish()
            };
            let (r_a, f_a, ab_a, p_a) = make_player(CANVAS_W as f32, CANVAS_H as f32, ODD_W, CANVAS_H);
            apply_nxcb_batch(p_a, build_odd_case(false));
            let (px_a, stride_a) = render_contain_odd(r_a, p_a);
            let (r_b, f_b, ab_b, p_b) = make_player(CANVAS_W as f32, CANVAS_H as f32, ODD_W, CANVAS_H);
            apply_nxcb_batch(p_b, build_odd_case(true));
            let (px_b, stride_b) = render_contain_odd(r_b, p_b);
            let mut max_d = 0u8;
            for y in 0..CANVAS_H as usize {
                for x in 0..ODD_W as usize {
                    let ao = y * stride_a + x * 4;
                    let bo = y * stride_b + x * 4;
                    for c in 0..4 {
                        max_d = max_d.max(px_a[ao + c].abs_diff(px_b[bo + c]));
                    }
                }
            }
            assert!(
                max_d <= 1,
                "half-pixel CONTAIN_CENTER must retain SceneTex with exact edge parity: max_diff={max_d}"
            );
            free_player(r_a, f_a, ab_a, p_a);
            free_player(r_b, f_b, ab_b, p_b);
        }
    });
}

#[cfg(feature = "apple-authored-msl")]
#[test]
fn static_leaf_filtered_image_cache_matches_cold_metal_pixels_across_transforms_and_invalidations() {
    use runtime_test_support::nxcb_wire::{WireCommandBuffer, WireObjectRef};

    const LAYOUT_COMPONENT: u16 = 409;
    const LAYOUT_STYLE: u16 = 420;
    const LAYOUT_PARTICIPANT: u16 = 1066;
    const LAYOUT_CSS_STYLE: u16 = 61000;
    const DISPLAY: u16 = 61000;
    const POSITION: u16 = 61002;
    const OVERFLOW_X: u16 = 61003;
    const OVERFLOW_Y: u16 = 61004;
    const WIDTH_KIND: u16 = 61021;
    const HEIGHT_KIND: u16 = 61024;
    const INSET_TOP_KIND: u16 = 61051;
    const INSET_LEFT_KIND: u16 = 61060;
    const VISIBILITY: u16 = 61109;
    const PROP_CORNER_RADIUS_TL: u16 = 640;
    const PROP_ROTATION: u16 = 15;
    const PROP_OPACITY: u16 = 18;
    const FILL: u16 = 20;
    const SOLID_COLOR: u16 = 18;
    const SOLID_COLOR_VALUE: u16 = 37;
    const TYPE_IMAGE: u16 = 100;
    const PROP_IMAGE_ASSET_ID: u16 = 206;
    const PROP_IMAGE_FIT: u16 = 974;
    const TYPE_BOX_FILTER: u16 = 61006;
    const PROP_FILTER_SATURATE: u16 = 61123;
    const PROP_FILTER_DROP_SHADOW_OFFSET_X: u16 = 61128;
    const PROP_FILTER_DROP_SHADOW_OFFSET_Y: u16 = 61129;
    const PROP_FILTER_DROP_SHADOW_BLUR: u16 = 61130;
    const PROP_FILTER_DROP_SHADOW_COLOR: u16 = 61131;

    // Minimal valid uncompressed RGBA8 PNG encoder (zero external crate deps).
    let encode_rgba_png = |w: u32, h: u32, rgba: &[u8]| -> Vec<u8> {
        let crc32 = |data: &[u8]| -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for &b in data {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    crc = if (crc & 1) != 0 {
                        (crc >> 1) ^ 0xEDB8_8320
                    } else {
                        crc >> 1
                    };
                }
            }
            !crc
        };
        let adler32 = |data: &[u8]| -> u32 {
            let mut a = 1u32;
            let mut b = 0u32;
            for &byte in data {
                a = (a + u32::from(byte)) % 65521;
                b = (b + a) % 65521;
            }
            (b << 16) | a
        };
        let push_chunk = |out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]| {
            out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            let start = out.len();
            out.extend_from_slice(tag);
            out.extend_from_slice(payload);
            let crc = crc32(&out[start..]);
            out.extend_from_slice(&crc.to_be_bytes());
        };
        let mut raw = Vec::with_capacity((w as usize * 4 + 1) * h as usize);
        for y in 0..h as usize {
            raw.push(0); // Filter type 0 (None)
            let row = y * w as usize * 4;
            raw.extend_from_slice(&rgba[row..row + w as usize * 4]);
        }
        let mut zlib = Vec::with_capacity(raw.len() + 64);
        zlib.push(0x78);
        zlib.push(0x01);
        let mut offset = 0usize;
        while offset < raw.len() {
            let len = (raw.len() - offset).min(65535);
            let is_last = u8::from(offset + len >= raw.len());
            zlib.push(is_last);
            zlib.extend_from_slice(&(len as u16).to_le_bytes());
            zlib.extend_from_slice(&(!(len as u16)).to_le_bytes());
            zlib.extend_from_slice(&raw[offset..offset + len]);
            offset += len;
        }
        zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

        let mut png = vec![137, 80, 78, 71, 13, 10, 26, 10];
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
        push_chunk(&mut png, b"IHDR", &ihdr);
        push_chunk(&mut png, b"IDAT", &zlib);
        push_chunk(&mut png, b"IEND", &[]);
        png
    };

    // Two visually rich, distinct 64x64 RGBA test photos (diagonal stripes + warm/cool palette).
    let make_photo_png = |variant: u8| -> Vec<u8> {
        let mut rgba = Vec::with_capacity(64 * 64 * 4);
        for y in 0..64u32 {
            for x in 0..64u32 {
                let diag = ((x + y) / 8) % 2 == 0;
                if variant == 0 {
                    let r = if diag { 235 } else { 40 + (x * 3) as u8 };
                    let g = if diag { 70 + (y * 2) as u8 } else { 190 };
                    let b = 60 + ((x + y) % 128) as u8;
                    rgba.extend_from_slice(&[r, g, b, 255]);
                } else {
                    let r = 30 + (y * 2) as u8;
                    let g = if diag { 220 } else { 60 };
                    let b = if diag { 245 } else { 140 + (x) as u8 };
                    rgba.extend_from_slice(&[r, g, b, 255]);
                }
            }
        }
        encode_rgba_png(64, 64, &rgba)
    };
    let photo_a_png = make_photo_png(0);
    let photo_b_png = make_photo_png(1);

    const PT_W: u32 = 160;
    const PT_H: u32 = 160;

    let make_player = |px_w: u32, px_h: u32| -> (
        *mut NuxRenderer,
        *mut NuxFile,
        *mut NuxArtboardInstance,
        *mut NuxPlayer,
    ) {
        let r = renderer(px_w, px_h);
        let mut file = ptr::null_mut();
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_file_new_empty_metal(
                    r,
                    PT_W as f32,
                    PT_H as f32,
                    &raw mut file,
                    &raw mut result,
                )
            },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };
        for (name, bytes) in [("photo_a.png", &photo_a_png), ("photo_b.png", &photo_b_png)] {
            let view = NuxStringView {
                data: name.as_ptr().cast(),
                len: name.len(),
            };
            assert_eq!(
                unsafe {
                    nux_file_register_image(file, view, bytes.as_ptr(), bytes.len(), 0.0, 0.0)
                },
                NuxStatus::Ok
            );
        }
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
        (r, file, artboard, player)
    };

    let free_player =
        |r: *mut NuxRenderer, file: *mut NuxFile, ab: *mut NuxArtboardInstance, p: *mut NuxPlayer| {
            assert_eq!(unsafe { nux_player_free(p) }, NuxStatus::Ok);
            assert_eq!(unsafe { nux_artboard_instance_free(ab) }, NuxStatus::Ok);
            assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
            assert_eq!(unsafe { nux_renderer_free(r) }, NuxStatus::Ok);
        };

    #[allow(clippy::too_many_arguments)]
    let build_scene = |left: f32,
                       top: f32,
                       w: f32,
                       h: f32,
                       rot: f32,
                       opacity: f32,
                       saturate: f32,
                       asset: &str,
                       hidden: bool,
                       with_badge: bool|
     -> Vec<u8> {
        let mut b = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b.create(1, LAYOUT_COMPONENT, Some(WireObjectRef::Loaded(0)), None)
            .create(2, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(1)), None)
            .set_unsigned(WireObjectRef::Id(2), DISPLAY, 1)
            .set_unsigned(WireObjectRef::Id(2), WIDTH_KIND, 1)
            .set_number(WireObjectRef::Id(2), WIDTH_KIND + 1, PT_W as f32)
            .set_unsigned(WireObjectRef::Id(2), HEIGHT_KIND, 1)
            .set_number(WireObjectRef::Id(2), HEIGHT_KIND + 1, PT_H as f32)
            .create(3, FILL, Some(WireObjectRef::Id(1)), None)
            .create(4, SOLID_COLOR, Some(WireObjectRef::Id(3)), None)
            .set_color(WireObjectRef::Id(4), SOLID_COLOR_VALUE, 0xFF18_1C24)
            .create(
                10,
                LAYOUT_COMPONENT,
                Some(WireObjectRef::Loaded(0)),
                Some(WireObjectRef::Id(1)),
            )
            .set_number(WireObjectRef::Id(10), PROP_ROTATION, rot)
            .set_number(WireObjectRef::Id(10), PROP_OPACITY, opacity)
            .create(11, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(10)), None)
            .set_unsigned(WireObjectRef::Id(11), DISPLAY, 1)
            .set_unsigned(WireObjectRef::Id(11), POSITION, 2)
            .set_unsigned(WireObjectRef::Id(11), INSET_LEFT_KIND, 1)
            .set_number(WireObjectRef::Id(11), INSET_LEFT_KIND + 1, left)
            .set_unsigned(WireObjectRef::Id(11), INSET_TOP_KIND, 1)
            .set_number(WireObjectRef::Id(11), INSET_TOP_KIND + 1, top)
            .set_unsigned(WireObjectRef::Id(11), WIDTH_KIND, 1)
            .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, w)
            .set_unsigned(WireObjectRef::Id(11), HEIGHT_KIND, 1)
            .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, h)
            .set_unsigned(WireObjectRef::Id(11), OVERFLOW_X, 2)
            .set_unsigned(WireObjectRef::Id(11), OVERFLOW_Y, 2)
            .create(12, LAYOUT_STYLE, Some(WireObjectRef::Id(10)), None)
            .set_number(WireObjectRef::Id(12), PROP_CORNER_RADIUS_TL, 12.0)
            .create(13, TYPE_BOX_FILTER, Some(WireObjectRef::Id(10)), None)
            .set_number(WireObjectRef::Id(13), PROP_FILTER_SATURATE, saturate)
            .set_number(WireObjectRef::Id(13), PROP_FILTER_DROP_SHADOW_OFFSET_X, 0.0)
            .set_number(WireObjectRef::Id(13), PROP_FILTER_DROP_SHADOW_OFFSET_Y, 5.0)
            .set_number(WireObjectRef::Id(13), PROP_FILTER_DROP_SHADOW_BLUR, 6.0)
            .set_color(WireObjectRef::Id(13), PROP_FILTER_DROP_SHADOW_COLOR, 0x9000_0000)
            .create(14, TYPE_IMAGE, Some(WireObjectRef::Id(10)), None)
            .set_asset(WireObjectRef::Id(14), PROP_IMAGE_ASSET_ID, asset)
            .set_unsigned(WireObjectRef::Id(14), PROP_IMAGE_FIT, 2)
            .create(15, LAYOUT_PARTICIPANT, Some(WireObjectRef::Id(14)), None)
            .create(16, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(14)), None)
            .set_unsigned(WireObjectRef::Id(16), WIDTH_KIND, 2)
            .set_number(WireObjectRef::Id(16), WIDTH_KIND + 1, 100.0)
            .set_unsigned(WireObjectRef::Id(16), HEIGHT_KIND, 2)
            .set_number(WireObjectRef::Id(16), HEIGHT_KIND + 1, 100.0)
            .set_unsigned(WireObjectRef::Id(16), VISIBILITY, u32::from(hidden));
        if with_badge {
            b.create(20, LAYOUT_COMPONENT, Some(WireObjectRef::Id(10)), None)
                .create(21, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(20)), None)
                .set_unsigned(WireObjectRef::Id(21), DISPLAY, 1)
                .set_unsigned(WireObjectRef::Id(21), POSITION, 2)
                .set_unsigned(WireObjectRef::Id(21), INSET_LEFT_KIND, 1)
                .set_number(WireObjectRef::Id(21), INSET_LEFT_KIND + 1, 10.0)
                .set_unsigned(WireObjectRef::Id(21), INSET_TOP_KIND, 1)
                .set_number(WireObjectRef::Id(21), INSET_TOP_KIND + 1, 10.0)
                .set_unsigned(WireObjectRef::Id(21), WIDTH_KIND, 1)
                .set_number(WireObjectRef::Id(21), WIDTH_KIND + 1, 24.0)
                .set_unsigned(WireObjectRef::Id(21), HEIGHT_KIND, 1)
                .set_number(WireObjectRef::Id(21), HEIGHT_KIND + 1, 24.0)
                .create(22, FILL, Some(WireObjectRef::Id(20)), None)
                .create(23, SOLID_COLOR, Some(WireObjectRef::Id(22)), None)
                .set_color(WireObjectRef::Id(23), SOLID_COLOR_VALUE, 0xFF00_FF40);
        }
        b.finish()
    };

    let assert_parity = |label: &str,
                         px_w: u32,
                         px_h: u32,
                         a: &[u8],
                         a_stride: usize,
                         b: &[u8],
                         b_stride: usize| {
        let mut max_d = 0u8;
        let mut max_xy = (0usize, 0usize);
        for y in 0..px_h as usize {
            for x in 0..px_w as usize {
                let ao = y * a_stride + x * 4;
                let bo = y * b_stride + x * 4;
                for c in 0..4 {
                    let d = a[ao + c].abs_diff(b[bo + c]);
                    if d > max_d {
                        max_d = d;
                        max_xy = (x, y);
                    }
                }
            }
        }
        assert!(
            max_d <= 1,
            "{label}: cached filtered leaf image diverged from cold Metal render: max_diff={max_d} at {max_xy:?} (cached={:?}, ref={:?})",
            &a[max_xy.1 * a_stride + max_xy.0 * 4..max_xy.1 * a_stride + max_xy.0 * 4 + 4],
            &b[max_xy.1 * b_stride + max_xy.0 * 4..max_xy.1 * b_stride + max_xy.0 * 4 + 4],
        );
    };

    autoreleasepool(|_| {
        // @3x Retina (480x480 px) cached player mutated through every steady,
        // translating, rotating, fading, and invalidation transition vs cold references!
        const PX3_W: u32 = PT_W * 3;
        const PX3_H: u32 = PT_H * 3;
        let (r, f, ab, p) = make_player(PX3_W, PX3_H);
        apply_nxcb_batch(
            p,
            build_scene(24.0, 24.0, 80.0, 80.0, 0.0, 1.0, 0.9, "photo_a.png", false, false),
        );
        // Frame 0 (cold) & Frame 1 (steady cache hit)
        let (f0_px, f0_st) = render_rect_layout_scale_readback(r, p, PX3_W, PX3_H, 3.0);
        let (f1_px, f1_st) = render_rect_layout_scale_readback(r, p, PX3_W, PX3_H, 3.0);
        assert_parity("steady @3x cache hit", PX3_W, PX3_H, &f1_px, f1_st, &f0_px, f0_st);

        // Frame 2a: pure fractional translation (cache hit!)
        let mut b_trans = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b_trans
            .set_number(WireObjectRef::Id(11), INSET_LEFT_KIND + 1, 46.3)
            .set_number(WireObjectRef::Id(11), INSET_TOP_KIND + 1, 38.7);
        apply_nxcb_batch(p, b_trans.finish());
        let (trans_px, trans_st) = render_rect_layout_scale_readback(r, p, PX3_W, PX3_H, 3.0);
        let (rc, fc, abc, pc) = make_player(PX3_W, PX3_H);
        apply_nxcb_batch(
            pc,
            build_scene(46.3, 38.7, 80.0, 80.0, 0.0, 1.0, 0.9, "photo_a.png", false, false),
        );
        let (ref_px, ref_st) = render_rect_layout_scale_readback(rc, pc, PX3_W, PX3_H, 3.0);
        assert_parity(
            "fractional translate @3x cache hit",
            PX3_W,
            PX3_H,
            &trans_px,
            trans_st,
            &ref_px,
            ref_st,
        );
        free_player(rc, fc, abc, pc);

        // Frame 2b: opacity fade on translated card (cache hit!)
        let mut b_op = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b_op.set_number(WireObjectRef::Id(10), PROP_OPACITY, 0.65);
        apply_nxcb_batch(p, b_op.finish());
        let (op_px, op_st) = render_rect_layout_scale_readback(r, p, PX3_W, PX3_H, 3.0);
        let (rc, fc, abc, pc) = make_player(PX3_W, PX3_H);
        apply_nxcb_batch(
            pc,
            build_scene(46.3, 38.7, 80.0, 80.0, 0.0, 0.65, 0.9, "photo_a.png", false, false),
        );
        let (ref_px, ref_st) = render_rect_layout_scale_readback(rc, pc, PX3_W, PX3_H, 3.0);
        assert_parity(
            "fractional translate + opacity @3x cache hit",
            PX3_W,
            PX3_H,
            &op_px,
            op_st,
            &ref_px,
            ref_st,
        );
        free_player(rc, fc, abc, pc);

        // Frame 2c: rotation on translated faded card (cache hit!)
        let mut b_rot = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b_rot.set_number(WireObjectRef::Id(10), PROP_ROTATION, 0.18);
        apply_nxcb_batch(p, b_rot.finish());
        let (xform_px, xform_st) = render_rect_layout_scale_readback(r, p, PX3_W, PX3_H, 3.0);
        let (rc, fc, abc, pc) = make_player(PX3_W, PX3_H);
        apply_nxcb_batch(
            pc,
            build_scene(46.3, 38.7, 80.0, 80.0, 0.18, 0.65, 0.9, "photo_a.png", false, false),
        );
        let (ref_px, ref_st) = render_rect_layout_scale_readback(rc, pc, PX3_W, PX3_H, 3.0);
        assert_parity(
            "fractional translate + rotate + opacity @3x cache hit",
            PX3_W,
            PX3_H,
            &xform_px,
            xform_st,
            &ref_px,
            ref_st,
        );
        free_player(rc, fc, abc, pc);

        // Frame 2d: negative-to-positive rotation sign flip (`-0.18 -> +0.18`)
        // verifies owner-local capture eliminates Manhattan AA corner sign flicker.
        let (rn, fn_, abn, pn) = make_player(PX3_W, PX3_H);
        apply_nxcb_batch(
            pn,
            build_scene(24.0, 24.0, 80.0, 80.0, -0.18, 0.65, 0.9, "photo_a.png", false, false),
        );
        let _ = render_rect_layout_scale_readback(rn, pn, PX3_W, PX3_H, 3.0);
        let mut bn = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        bn.set_number(WireObjectRef::Id(11), INSET_LEFT_KIND + 1, 46.3)
            .set_number(WireObjectRef::Id(11), INSET_TOP_KIND + 1, 38.7)
            .set_number(WireObjectRef::Id(10), PROP_ROTATION, 0.18);
        apply_nxcb_batch(pn, bn.finish());
        let (neg_px, neg_st) = render_rect_layout_scale_readback(rn, pn, PX3_W, PX3_H, 3.0);
        assert_parity(
            "rotation sign-flip (-0.18 -> +0.18) @3x cache hit",
            PX3_W,
            PX3_H,
            &neg_px,
            neg_st,
            &ref_px,
            ref_st,
        );
        free_player(rn, fn_, abn, pn);

        // Frame 3: filter param change (`saturate(0.9) -> saturate(0.2)`) invalidates cleanly!
        let mut b_sat = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b_sat.set_number(WireObjectRef::Id(13), PROP_FILTER_SATURATE, 0.2);
        apply_nxcb_batch(p, b_sat.finish());
        let (sat_px, sat_st) = render_rect_layout_scale_readback(r, p, PX3_W, PX3_H, 3.0);
        let (rc, fc, abc, pc) = make_player(PX3_W, PX3_H);
        apply_nxcb_batch(
            pc,
            build_scene(46.3, 38.7, 80.0, 80.0, 0.18, 0.65, 0.2, "photo_a.png", false, false),
        );
        let (ref_px, ref_st) = render_rect_layout_scale_readback(rc, pc, PX3_W, PX3_H, 3.0);
        assert_parity(
            "filter param invalidation @3x",
            PX3_W,
            PX3_H,
            &sat_px,
            sat_st,
            &ref_px,
            ref_st,
        );
        free_player(rc, fc, abc, pc);

        // Frame 4: image asset swap (`photo_a.png -> photo_b.png`) + resize invalidates cleanly!
        let mut b_swap = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b_swap
            .set_asset(WireObjectRef::Id(14), PROP_IMAGE_ASSET_ID, "photo_b.png")
            .set_number(WireObjectRef::Id(11), WIDTH_KIND + 1, 92.0)
            .set_number(WireObjectRef::Id(11), HEIGHT_KIND + 1, 88.0)
            .set_number(WireObjectRef::Id(10), PROP_ROTATION, 0.0)
            .set_number(WireObjectRef::Id(10), PROP_OPACITY, 1.0);
        apply_nxcb_batch(p, b_swap.finish());
        let (swap_px, swap_st) = render_rect_layout_scale_readback(r, p, PX3_W, PX3_H, 3.0);
        let (rc, fc, abc, pc) = make_player(PX3_W, PX3_H);
        apply_nxcb_batch(
            pc,
            build_scene(46.3, 38.7, 92.0, 88.0, 0.0, 1.0, 0.2, "photo_b.png", false, false),
        );
        let (ref_px, ref_st) = render_rect_layout_scale_readback(rc, pc, PX3_W, PX3_H, 3.0);
        assert_parity(
            "image swap + resize invalidation @3x",
            PX3_W,
            PX3_H,
            &swap_px,
            swap_st,
            &ref_px,
            ref_st,
        );
        free_player(rc, fc, abc, pc);

        // Frame 5: DPR change (`@3x -> @2x`) invalidates cleanly!
        const PX2_W: u32 = PT_W * 2;
        const PX2_H: u32 = PT_H * 2;
        let mut resize_outcome = NuxRendererOutcome::default();
        let mut resize_result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_renderer_resize(r, PX2_W, PX2_H, &raw mut resize_outcome, &raw mut resize_result)
            },
            NuxStatus::Ok
        );
        unsafe { assert_result(resize_result, NuxStatus::Ok) };
        let (dpr_px, dpr_st) = render_rect_layout_scale_readback(r, p, PX2_W, PX2_H, 2.0);
        let (rc, fc, abc, pc) = make_player(PX2_W, PX2_H);
        apply_nxcb_batch(
            pc,
            build_scene(46.3, 38.7, 92.0, 88.0, 0.0, 1.0, 0.2, "photo_b.png", false, false),
        );
        let (ref_px, ref_st) = render_rect_layout_scale_readback(rc, pc, PX2_W, PX2_H, 2.0);
        assert_parity(
            "DPR change 3x->2x invalidation",
            PX2_W,
            PX2_H,
            &dpr_px,
            dpr_st,
            &ref_px,
            ref_st,
        );
        free_player(rc, fc, abc, pc);

        // Frame 6: warm @3x cache, then toggle visibility hidden -> invalidates & clears image!
        let mut resize_result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_renderer_resize(r, PX3_W, PX3_H, &raw mut resize_outcome, &raw mut resize_result)
            },
            NuxStatus::Ok
        );
        unsafe { assert_result(resize_result, NuxStatus::Ok) };
        let _ = render_rect_layout_scale_readback(r, p, PX3_W, PX3_H, 3.0);
        let mut b_hide = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b_hide.set_unsigned(WireObjectRef::Id(16), VISIBILITY, 1);
        apply_nxcb_batch(p, b_hide.finish());
        let (hide_px, hide_st) = render_rect_layout_scale_readback(r, p, PX3_W, PX3_H, 3.0);
        let (rc, fc, abc, pc) = make_player(PX3_W, PX3_H);
        apply_nxcb_batch(
            pc,
            build_scene(46.3, 38.7, 92.0, 88.0, 0.0, 1.0, 0.2, "photo_b.png", true, false),
        );
        let (ref_px, ref_st) = render_rect_layout_scale_readback(rc, pc, PX3_W, PX3_H, 3.0);
        assert_parity(
            "visibility hidden invalidation @3x",
            PX3_W,
            PX3_H,
            &hide_px,
            hide_st,
            &ref_px,
            ref_st,
        );
        free_player(rc, fc, abc, pc);

        // Frame 7: restore visible (re-cache) then mount painted child badge -> invalidates cache!
        let mut b_show = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b_show.set_unsigned(WireObjectRef::Id(16), VISIBILITY, 0);
        apply_nxcb_batch(p, b_show.finish());
        let _ = render_rect_layout_scale_readback(r, p, PX3_W, PX3_H, 3.0);
        let mut b_child = WireCommandBuffer::new(NUX_SCENE_COMMAND_SCHEMA_DIGEST);
        b_child
            .create(20, LAYOUT_COMPONENT, Some(WireObjectRef::Id(10)), None)
            .create(21, LAYOUT_CSS_STYLE, Some(WireObjectRef::Id(20)), None)
            .set_unsigned(WireObjectRef::Id(21), DISPLAY, 1)
            .set_unsigned(WireObjectRef::Id(21), POSITION, 2)
            .set_unsigned(WireObjectRef::Id(21), INSET_LEFT_KIND, 1)
            .set_number(WireObjectRef::Id(21), INSET_LEFT_KIND + 1, 10.0)
            .set_unsigned(WireObjectRef::Id(21), INSET_TOP_KIND, 1)
            .set_number(WireObjectRef::Id(21), INSET_TOP_KIND + 1, 10.0)
            .set_unsigned(WireObjectRef::Id(21), WIDTH_KIND, 1)
            .set_number(WireObjectRef::Id(21), WIDTH_KIND + 1, 24.0)
            .set_unsigned(WireObjectRef::Id(21), HEIGHT_KIND, 1)
            .set_number(WireObjectRef::Id(21), HEIGHT_KIND + 1, 24.0)
            .create(22, FILL, Some(WireObjectRef::Id(20)), None)
            .create(23, SOLID_COLOR, Some(WireObjectRef::Id(22)), None)
            .set_color(WireObjectRef::Id(23), SOLID_COLOR_VALUE, 0xFF00_FF40);
        apply_nxcb_batch(p, b_child.finish());
        let (child_px, child_st) = render_rect_layout_scale_readback(r, p, PX3_W, PX3_H, 3.0);
        let (rc, fc, abc, pc) = make_player(PX3_W, PX3_H);
        apply_nxcb_batch(
            pc,
            build_scene(46.3, 38.7, 92.0, 88.0, 0.0, 1.0, 0.2, "photo_b.png", false, true),
        );
        let (ref_px, ref_st) = render_rect_layout_scale_readback(rc, pc, PX3_W, PX3_H, 3.0);
        assert_parity(
            "child mount invalidation @3x",
            PX3_W,
            PX3_H,
            &child_px,
            child_st,
            &ref_px,
            ref_st,
        );
        free_player(rc, fc, abc, pc);
        free_player(r, f, ab, p);
    });
}

#[cfg(feature = "apple-authored-msl")]
#[test]
fn pooled_filter_shader_outputs_and_shared_scratch_match_cold_metal_pixels_and_preserve_feedback() {
    use nux::engine::{NxcbBuilder, ObjectRef};
    use primer_folder::{ShaderGeometryKind, ShaderHookKind, compile_hook_shader_asset};

    const LAYOUT_COMPONENT: u16 = 409;
    const LAYOUT_CSS_STYLE: u16 = 61000;
    const DISPLAY: u16 = 61000;
    const POSITION: u16 = 61002;
    const WIDTH_KIND: u16 = 61021;
    const HEIGHT_KIND: u16 = 61024;
    const INSET_TOP_KIND: u16 = 61051;
    const INSET_LEFT_KIND: u16 = 61060;
    const FILL: u16 = 20;
    const SOLID_COLOR: u16 = 18;
    const SOLID_COLOR_VALUE: u16 = 37;
    const TYPE_BOX_FILTER: u16 = 61006;
    const PROP_FILTER_BLUR: u16 = 61120;
    const PROP_FILTER_DROP_SHADOW_OFFSET_Y: u16 = 61129;
    const PROP_FILTER_DROP_SHADOW_BLUR: u16 = 61130;
    const PROP_FILTER_DROP_SHADOW_COLOR: u16 = 61131;
    const PROP_BACKDROP_BLUR: u16 = 61132;
    const TYPE_SHADER_DRAWABLE: u16 = 63000;
    const TYPE_SHADER_EFFECT: u16 = 63001;
    const PROP_SHADER_DRAWABLE_ASSET_ID: u16 = 63000;
    const PROP_SHADER_EFFECT_ASSET_ID: u16 = 63010;

    const INVERT_EFFECT_WGSL: &str = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let c = textureSample(nux_layer, nux_sampler, in.uv);
    return vec4<f32>((1.0 - c.rgb) * c.a, c.a);
}
"#;
    const ACCUM_FEEDBACK_WGSL: &str = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let prev = textureSample(nux_prev, nux_sampler, in.uv);
    let r = min(prev.r + 0.25, 1.0);
    return vec4<f32>(r, 0.1, 0.2, 1.0);
}
"#;
    let invert_rstb = compile_hook_shader_asset(
        INVERT_EFFECT_WGSL,
        ShaderHookKind::LayerEffect,
        ShaderGeometryKind::Quad,
    )
    .expect("compile invert.wgsl");
    let feedback_rstb = compile_hook_shader_asset(
        ACCUM_FEEDBACK_WGSL,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect("compile feedback.wgsl");

    const W: u32 = 256;
    const H: u32 = 192;

    let make_player = || -> (
        *mut NuxRenderer,
        *mut NuxFile,
        *mut NuxArtboardInstance,
        *mut NuxPlayer,
    ) {
        let r = renderer(W, H);
        let mut file = ptr::null_mut();
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe { nux_file_new_empty_metal(r, W as f32, H as f32, &raw mut file, &raw mut result) },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };
        for (name, bytes) in [
            ("shaders/invert.wgsl", &invert_rstb),
            ("shaders/feedback.wgsl", &feedback_rstb),
        ] {
            assert_eq!(
                unsafe {
                    nux_file_register_shader_with_trusted_native_shaders(
                        file,
                        NuxStringView {
                            data: name.as_ptr().cast(),
                            len: name.len(),
                        },
                        bytes.as_ptr(),
                        bytes.len(),
                    )
                },
                NuxStatus::Ok
            );
        }
        let mut ab = ptr::null_mut();
        let mut p = ptr::null_mut();
        assert_eq!(unsafe { nux_artboard_instance_new(file, 0, &raw mut ab) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_player_new_static(ab, &raw mut p) }, NuxStatus::Ok);
        (r, file, ab, p)
    };
    let free_player =
        |r: *mut NuxRenderer, f: *mut NuxFile, ab: *mut NuxArtboardInstance, p: *mut NuxPlayer| {
            assert_eq!(unsafe { nux_player_free(p) }, NuxStatus::Ok);
            assert_eq!(unsafe { nux_artboard_instance_free(ab) }, NuxStatus::Ok);
            assert_eq!(unsafe { nux_file_free(f) }, NuxStatus::Ok);
            assert_eq!(unsafe { nux_renderer_free(r) }, NuxStatus::Ok);
        };

    // Scene with 3 differently-sized blurred/shadowed siblings sharing ONE FilterScratchPool,
    // a ShaderEffect sibling, and a backdrop-filter overlay.
    let build_multi_scene = |show_branch_b: bool| -> Vec<u8> {
        let mut b = NxcbBuilder::new();
        b.create(1, LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), WIDTH_KIND + 1, W as f32)
            .set_unsigned(ObjectRef::Id(2), HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), HEIGHT_KIND + 1, H as f32)
            .create(3, FILL, Some(ObjectRef::Id(1)), None)
            .create(4, SOLID_COLOR, Some(ObjectRef::Id(3)), None)
            .set_color(ObjectRef::Id(4), SOLID_COLOR_VALUE, 0xFF14_1820);
        // Large card (100x70) blurred + drop-shadowed -> warms large scratch pyramid
        b.create(10, LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(11, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(10)), None)
            .set_unsigned(ObjectRef::Id(11), DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(11), POSITION, 2)
            .set_unsigned(ObjectRef::Id(11), INSET_LEFT_KIND, 1)
            .set_number(ObjectRef::Id(11), INSET_LEFT_KIND + 1, 12.0)
            .set_unsigned(ObjectRef::Id(11), INSET_TOP_KIND, 1)
            .set_number(ObjectRef::Id(11), INSET_TOP_KIND + 1, 12.0)
            .set_unsigned(ObjectRef::Id(11), WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(11), WIDTH_KIND + 1, 100.0)
            .set_unsigned(ObjectRef::Id(11), HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(11), HEIGHT_KIND + 1, 70.0)
            .create(12, FILL, Some(ObjectRef::Id(10)), None)
            .create(13, SOLID_COLOR, Some(ObjectRef::Id(12)), None)
            .set_color(ObjectRef::Id(13), SOLID_COLOR_VALUE, 0xFFFF_20A0)
            .create(14, TYPE_BOX_FILTER, Some(ObjectRef::Id(10)), None)
            .set_number(ObjectRef::Id(14), PROP_FILTER_BLUR, 5.0)
            .set_number(ObjectRef::Id(14), PROP_FILTER_DROP_SHADOW_OFFSET_Y, 4.0)
            .set_number(ObjectRef::Id(14), PROP_FILTER_DROP_SHADOW_BLUR, 6.0)
            .set_color(ObjectRef::Id(14), PROP_FILTER_DROP_SHADOW_COLOR, 0xB000_0000);
        // Smaller card (44x36) blurred right after large bright magenta card -> must show 0 bleed!
        b.create(20, LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(21, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(20)), None)
            .set_unsigned(ObjectRef::Id(21), DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(21), POSITION, 2)
            .set_unsigned(ObjectRef::Id(21), INSET_LEFT_KIND, 1)
            .set_number(ObjectRef::Id(21), INSET_LEFT_KIND + 1, 140.0)
            .set_unsigned(ObjectRef::Id(21), INSET_TOP_KIND, 1)
            .set_number(ObjectRef::Id(21), INSET_TOP_KIND + 1, 16.0)
            .set_unsigned(ObjectRef::Id(21), WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(21), WIDTH_KIND + 1, 44.0)
            .set_unsigned(ObjectRef::Id(21), HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(21), HEIGHT_KIND + 1, 36.0)
            .create(22, FILL, Some(ObjectRef::Id(20)), None)
            .create(23, SOLID_COLOR, Some(ObjectRef::Id(22)), None)
            .set_color(ObjectRef::Id(23), SOLID_COLOR_VALUE, 0xFF00_E040)
            .create(24, TYPE_BOX_FILTER, Some(ObjectRef::Id(20)), None)
            .set_number(ObjectRef::Id(24), PROP_FILTER_BLUR, 3.0);
        // Conditional ShaderEffect branch A (id=30) vs branch B (id=40)
        for (base, color) in [(30u64, 0xFF20_60FFu32), (40u64, 0xFFFF_C020u32)] {
            b.create(base, LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
                .create(base + 1, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(base)), None)
                .set_unsigned(ObjectRef::Id(base + 1), DISPLAY, 1)
                .set_unsigned(ObjectRef::Id(base + 1), POSITION, 2)
                .set_unsigned(ObjectRef::Id(base + 1), INSET_LEFT_KIND, 1)
                .set_number(ObjectRef::Id(base + 1), INSET_LEFT_KIND + 1, 16.0)
                .set_unsigned(ObjectRef::Id(base + 1), INSET_TOP_KIND, 1)
                .set_number(ObjectRef::Id(base + 1), INSET_TOP_KIND + 1, 108.0)
                .set_unsigned(ObjectRef::Id(base + 1), WIDTH_KIND, 1)
                .set_number(ObjectRef::Id(base + 1), WIDTH_KIND + 1, 68.0)
                .set_unsigned(ObjectRef::Id(base + 1), HEIGHT_KIND, 1)
                .set_number(ObjectRef::Id(base + 1), HEIGHT_KIND + 1, 52.0)
                .create(base + 2, FILL, Some(ObjectRef::Id(base)), None)
                .create(base + 3, SOLID_COLOR, Some(ObjectRef::Id(base + 2)), None)
                .set_color(ObjectRef::Id(base + 3), SOLID_COLOR_VALUE, color)
                .create(base + 4, TYPE_SHADER_EFFECT, Some(ObjectRef::Id(base)), None)
                .set_asset(
                    ObjectRef::Id(base + 4),
                    PROP_SHADER_EFFECT_ASSET_ID,
                    "shaders/invert.wgsl",
                );
        }
        b.sleep(true, &[ObjectRef::Id(if show_branch_b { 30 } else { 40 })]);
        // Backdrop-filter glass pill over the right side
        b.create(50, LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(51, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(50)), None)
            .set_unsigned(ObjectRef::Id(51), DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(51), POSITION, 2)
            .set_unsigned(ObjectRef::Id(51), INSET_LEFT_KIND, 1)
            .set_number(ObjectRef::Id(51), INSET_LEFT_KIND + 1, 120.0)
            .set_unsigned(ObjectRef::Id(51), INSET_TOP_KIND, 1)
            .set_number(ObjectRef::Id(51), INSET_TOP_KIND + 1, 96.0)
            .set_unsigned(ObjectRef::Id(51), WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(51), WIDTH_KIND + 1, 96.0)
            .set_unsigned(ObjectRef::Id(51), HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(51), HEIGHT_KIND + 1, 64.0)
            .create(52, FILL, Some(ObjectRef::Id(50)), None)
            .create(53, SOLID_COLOR, Some(ObjectRef::Id(52)), None)
            .set_color(ObjectRef::Id(53), SOLID_COLOR_VALUE, 0x40FF_FFFF)
            .create(54, TYPE_BOX_FILTER, Some(ObjectRef::Id(50)), None)
            .set_number(ObjectRef::Id(54), PROP_BACKDROP_BLUR, 6.0);
        b.finish()
    };

    autoreleasepool(|_| {
        // 1. Render warm multi-frame sequence toggling branches A -> B -> A -> B,
        //    then verify exact Metal pixel parity against a fresh cold branch-B player!
        let (r, f, ab, p) = make_player();
        apply_nxcb_batch(p, build_multi_scene(false));
        let _ = render_rect_layout_scale_readback(r, p, W, H, 1.0);
        for step in 0..4usize {
            let mut toggle = NxcbBuilder::new();
            if step % 2 == 0 {
                toggle
                    .sleep(true, &[ObjectRef::Id(30)])
                    .sleep(false, &[ObjectRef::Id(40)]);
            } else {
                toggle
                    .sleep(true, &[ObjectRef::Id(40)])
                    .sleep(false, &[ObjectRef::Id(30)]);
            }
            apply_nxcb_batch(p, toggle.finish());
            let _ = render_rect_layout_scale_readback(r, p, W, H, 1.0);
        }
        // Final toggle to branch B (step 4 -> B active)
        let mut to_b = NxcbBuilder::new();
        to_b.sleep(true, &[ObjectRef::Id(30)])
            .sleep(false, &[ObjectRef::Id(40)]);
        apply_nxcb_batch(p, to_b.finish());
        let (warm_px, warm_st) = render_rect_layout_scale_readback(r, p, W, H, 1.0);

        let (rc, fc, abc, pc) = make_player();
        apply_nxcb_batch(pc, build_multi_scene(true));
        let (cold_px, cold_st) = render_rect_layout_scale_readback(rc, pc, W, H, 1.0);

        let mut max_d = 0u8;
        let mut max_xy = (0usize, 0usize);
        for y in 0..H as usize {
            for x in 0..W as usize {
                let wo = y * warm_st + x * 4;
                let co = y * cold_st + x * 4;
                for c in 0..4 {
                    let d = warm_px[wo + c].abs_diff(cold_px[co + c]);
                    if d > max_d {
                        max_d = d;
                        max_xy = (x, y);
                    }
                }
            }
        }
        assert!(
            max_d <= 1,
            "pooled multi-filter + ShaderEffect + backdrop-filter diverged from cold Metal render: max_diff={max_d} at {max_xy:?}"
        );
        free_player(rc, fc, abc, pc);
        free_player(r, f, ab, p);

        // 2. `nux_prev` temporal feedback shader MUST retain cross-frame history accurately!
        let (rf, ff, abf, pf) = make_player();
        let mut fb = NxcbBuilder::new();
        fb.create(1, LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), WIDTH_KIND + 1, 64.0)
            .set_unsigned(ObjectRef::Id(2), HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), HEIGHT_KIND + 1, 64.0)
            .create(3, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(1)), None)
            .set_asset(
                ObjectRef::Id(3),
                PROP_SHADER_DRAWABLE_ASSET_ID,
                "shaders/feedback.wgsl",
            );
        apply_nxcb_batch(pf, fb.finish());
        let mut red_samples = [0u8; 3];
        for slot in &mut red_samples {
            let _ = scheduling(pf, 1.0 / 60.0);
            let (px, st) = render_rect_layout_scale_readback(rf, pf, W, H, 1.0);
            let off = 32 * st + 32 * 4;
            // BGRA8Unorm: index +2 is Red channel.
            *slot = px[off + 2];
        }
        assert!(
            red_samples[0] >= 50
                && red_samples[1] > red_samples[0] + 40
                && red_samples[2] > red_samples[1] + 40,
            "nux_prev temporal feedback must accumulate across frames (red={red_samples:?})"
        );
        free_player(rf, ff, abf, pf);
    });
}
