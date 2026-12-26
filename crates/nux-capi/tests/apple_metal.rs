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
