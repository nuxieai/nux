#![cfg(all(feature = "apple-metal", any(target_os = "ios", target_os = "macos")))]
#![allow(
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    reason = "Apple ABI integration tests use bounded fixture dimensions and explicit FFI assertions"
)]

use nux_capi::*;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2_core_foundation::CGSize;
use objc2_metal::{MTLBuffer, MTLDevice, MTLPixelFormat, MTLResourceOptions};
use objc2_quartz_core::CAMetalLayer;
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr;

#[path = "support/solid_fill.rs"]
mod solid_fill;
use solid_fill::{ARTBOARD_SIZE, FILL_RGBA, solid_fill_artboard};

#[cfg(feature = "scripting")]
#[path = "support/composed_import.rs"]
mod composed_import;
#[cfg(feature = "scripting")]
use composed_import::scripted_view_model_asset_fixture;

#[cfg(all(feature = "scripting", feature = "apple-authored-msl"))]
#[path = "support/apple_metal_authored_gpu_canvas.rs"]
mod authored_gpu_canvas;

struct AppleDecodeProbe {
    pixels: Vec<u8>,
    calls: usize,
    retains: usize,
    releases: usize,
    nested_abi: u32,
}

unsafe extern "C" fn retain_decode_pixels(owner: *mut c_void) {
    let probe = unsafe { &mut *owner.cast::<AppleDecodeProbe>() };
    probe.retains += 1;
    probe.nested_abi = unsafe { nux_capi_abi_version() };
}

unsafe extern "C" fn release_decode_pixels(owner: *mut c_void) {
    let probe = unsafe { &mut *owner.cast::<AppleDecodeProbe>() };
    probe.releases += 1;
}

unsafe extern "C" fn decode_apple_image(
    context: *mut c_void,
    request: *const NuxImageDecodeRequest,
    out_image: *mut NuxDecodedImage,
) -> NuxAssetCallbackStatus {
    let probe = unsafe { &mut *context.cast::<AppleDecodeProbe>() };
    let request = unsafe { &*request };
    let encoded = unsafe { std::slice::from_raw_parts(request.encoded.data, request.encoded.len) };
    let decoded = nux_image_codec::decode_image_rgba(encoded).expect("fixture image decodes");
    probe.calls += 1;
    probe.pixels = decoded.pixels;
    unsafe {
        *out_image = NuxDecodedImage {
            width: decoded.width,
            height: decoded.height,
            row_bytes: decoded.width * 4,
            pixel_format: NUX_PIXEL_FORMAT_RGBA8_PREMULTIPLIED_SRGB,
            pixels: NuxRetainedBytes {
                data: probe.pixels.as_ptr(),
                len: probe.pixels.len(),
                owner: context,
                retain: Some(retain_decode_pixels),
                release: Some(release_decode_pixels),
                ..NuxRetainedBytes::default()
            },
            ..NuxDecodedImage::default()
        };
    }
    NUX_ASSET_CALLBACK_STATUS_OK
}

fn fixture_bytes(name: &str) -> Vec<u8> {
    let path = PathBuf::from(
        std::env::var_os("NUX_RUNTIME_DIR")
            .or_else(|| std::env::var_os("RIVE_RUNTIME_DIR"))
            .unwrap_or_else(|| "/Users/levi/dev/oss/rive-runtime".into()),
    )
    .join("tests/unit_tests/assets")
    .join(name);
    std::fs::read(path).expect("read fixture")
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

fn player_retaining_released_import_owners(
    renderer: *mut NuxRenderer,
    fixture: &str,
    artboard_index: usize,
) -> *mut NuxPlayer {
    let bytes = fixture_bytes(fixture);
    let mut file = ptr::null_mut();
    let mut result = ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_file_import_metal(
                renderer,
                bytes.as_ptr(),
                bytes.len(),
                &NuxFileImportConfig::default(),
                &raw mut file,
                &raw mut result,
            )
        },
        NuxStatus::Ok
    );
    unsafe { assert_result(result, NuxStatus::Ok) };
    let mut artboard = ptr::null_mut();
    assert_eq!(
        unsafe { nux_artboard_instance_new(file, artboard_index, &raw mut artboard) },
        NuxStatus::Ok
    );
    let mut player = ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_static(artboard, &raw mut player) },
        NuxStatus::Ok
    );
    assert!(
        scheduling(player, 0.0).render_required,
        "the exact runtime requires an initial advance before its first draw"
    );
    assert_eq!(
        unsafe { nux_artboard_instance_free(artboard) },
        NuxStatus::Ok
    );
    assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
    player
}

fn asset_hook_player(
    renderer: *mut NuxRenderer,
    fixture: &str,
) -> (*mut NuxPlayer, Box<AppleDecodeProbe>) {
    let bytes = fixture_bytes(fixture);
    let mut probe = Box::new(AppleDecodeProbe {
        pixels: Vec::new(),
        calls: 0,
        retains: 0,
        releases: 0,
        nested_abi: NUX_CAPI_ABI_VERSION,
    });
    let hooks = NuxAssetHooks {
        context: std::ptr::from_mut(probe.as_mut()).cast(),
        decode_image: Some(decode_apple_image),
        ..NuxAssetHooks::default()
    };
    let mut file = ptr::null_mut();
    let mut result = ptr::null_mut();
    let config = NuxFileImportConfig {
        asset_hooks: &hooks,
        ..NuxFileImportConfig::default()
    };
    assert_eq!(
        unsafe {
            nux_file_import_metal(
                renderer,
                bytes.as_ptr(),
                bytes.len(),
                &config,
                &raw mut file,
                &raw mut result,
            )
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
        "the exact runtime requires an initial advance before its first draw"
    );
    assert_eq!(
        unsafe { nux_artboard_instance_free(artboard) },
        NuxStatus::Ok
    );
    assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
    (player, probe)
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
        let bytes = solid_fill_artboard();
        let mut file = ptr::null_mut();
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_file_import_metal(
                    renderer,
                    bytes.as_ptr(),
                    bytes.len(),
                    &NuxFileImportConfig::default(),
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
        assert!(scheduling(player, 0.0).render_required);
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
        let [red, green, blue, alpha] = FILL_RGBA;
        assert_eq!(&pixels[center..center + 4], &[blue, green, red, alpha]);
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
fn solid_fill_renders_authored_pixels_on_metal() {
    autoreleasepool(|_| {
        let required = live_metal_test_required();
        let bytes = solid_fill_artboard();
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
                nux_file_import_metal(
                    renderer,
                    bytes.as_ptr(),
                    bytes.len(),
                    &NuxFileImportConfig::default(),
                    &raw mut file,
                    &raw mut result,
                )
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
            "the exact runtime requires an initial advance before its first draw"
        );

        let surface = readable_layer(renderer, ARTBOARD_SIZE, ARTBOARD_SIZE);
        let Some(drawable) = surface.nextDrawable() else {
            assert!(!required, "required live Metal drawable is unavailable");
            assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
            assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
            assert_eq!(
                unsafe { nux_artboard_instance_free(artboard) },
                NuxStatus::Ok
            );
            assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
            return;
        };
        let stride = (ARTBOARD_SIZE as usize * 4).next_multiple_of(256);
        let length = stride * ARTBOARD_SIZE as usize;
        let buffer = surface
            .device()
            .expect("Metal device")
            .newBufferWithLength_options(length, MTLResourceOptions::StorageModeShared)
            .expect("shared readback buffer");
        let mut request = operation(
            NUX_METAL_DRAWABLE_STATE_AVAILABLE,
            Retained::as_ptr(&drawable).cast_mut().cast(),
        );
        request.readback_buffer = Retained::as_ptr(&buffer).cast_mut().cast();
        request.readback_bytes_per_row = stride;
        let outcome = unsafe { render(renderer, player, request, NuxStatus::Ok) };
        assert_eq!(outcome.disposition, NUX_RENDERER_DISPOSITION_PRESENTED);
        assert!(outcome.draw_calls > 0, "solid fill must submit draw work");

        let pixels =
            unsafe { std::slice::from_raw_parts(buffer.contents().as_ptr().cast::<u8>(), length) };
        let center = ARTBOARD_SIZE as usize / 2 * stride + ARTBOARD_SIZE as usize / 2 * 4;
        let [blue, green, red, alpha] = pixels
            .get(center..)
            .and_then(|tail| tail.first_chunk::<4>())
            .copied()
            .expect("Metal drawable contains its center pixel");
        let sampled_rgba = [red, green, blue, alpha];
        eprintln!("METAL_SOLID_FILL_SAMPLE: rgba={sampled_rgba:?} expected={FILL_RGBA:?}");
        let tolerance = 2;
        assert_ne!(
            sampled_rgba,
            [0, 0, 0, 0xff],
            "non-black authored fill regressed to opaque black"
        );
        assert!(
            sampled_rgba
                .iter()
                .zip(FILL_RGBA)
                .all(|(actual, expected)| actual.abs_diff(expected) <= tolerance),
            "Metal center pixel {sampled_rgba:?} did not match authored fill {FILL_RGBA:?}"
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
        let bytes = solid_fill_artboard();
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
                nux_file_import_metal(
                    renderer,
                    bytes.as_ptr(),
                    bytes.len(),
                    &NuxFileImportConfig::default(),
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
        assert!(scheduling(player, 0.0).render_required);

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
fn layout_fit_renders_at_surface_scale() {
    assert_layout_pixels(
        64.0,
        128.0,
        2.0,
        &[(64, 32, true), (64, 160, false), (112, 112, true)],
    );
}

#[test]
fn layout_fit_preserves_scale_when_layout_is_smaller_than_surface() {
    assert_layout_pixels(
        64.0,
        64.0,
        1.0,
        &[(64, 128, true), (16, 128, false), (64, 80, false)],
    );
}

fn assert_layout_pixels(width: f32, height: f32, scale: f32, samples: &[(usize, usize, bool)]) {
    autoreleasepool(|_| {
        let required = live_metal_test_required();
        let bytes = solid_fill_artboard();
        let mut renderer = ptr::null_mut();
        let mut result = ptr::null_mut();
        let create_status =
            unsafe { nux_renderer_new_metal(128, 256, &raw mut renderer, &raw mut result) };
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
                nux_file_import_metal(
                    renderer,
                    bytes.as_ptr(),
                    bytes.len(),
                    &NuxFileImportConfig::default(),
                    &raw mut file,
                    &raw mut result,
                )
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
        assert_eq!(
            unsafe { nux_player_layout_size_set(player, width, height) },
            NuxStatus::Ok
        );
        assert!(
            scheduling(player, 0.0).render_required,
            "the exact runtime requires an initial advance before its first draw"
        );

        let surface = readable_layer(renderer, 128, 256);
        let Some(drawable) = surface.nextDrawable() else {
            assert!(!required, "required live Metal drawable is unavailable");
            assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
            assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
            assert_eq!(
                unsafe { nux_artboard_instance_free(artboard) },
                NuxStatus::Ok
            );
            assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
            return;
        };
        let stride = 512;
        let length = stride * 256;
        let buffer = surface
            .device()
            .expect("Metal device")
            .newBufferWithLength_options(length, MTLResourceOptions::StorageModeShared)
            .expect("shared readback buffer");
        let mut request = operation(
            NUX_METAL_DRAWABLE_STATE_AVAILABLE,
            Retained::as_ptr(&drawable).cast_mut().cast(),
        );
        request.fit = NUX_RENDERER_FIT_LAYOUT;
        request.layout_scale_factor = scale;
        request.readback_buffer = Retained::as_ptr(&buffer).cast_mut().cast();
        request.readback_bytes_per_row = stride;
        let outcome = unsafe { render(renderer, player, request, NuxStatus::Ok) };
        assert_eq!(outcome.disposition, NUX_RENDERER_DISPOSITION_PRESENTED);
        assert!(outcome.draw_calls > 0, "solid fill must submit draw work");

        let pixels =
            unsafe { std::slice::from_raw_parts(buffer.contents().as_ptr().cast::<u8>(), length) };
        for &(x, y, filled) in samples {
            let offset = y * stride + x * 4;
            let [blue, green, red, alpha] = pixels[offset..offset + 4].try_into().unwrap();
            let actual = [red, green, blue, alpha];
            let expected = if filled {
                FILL_RGBA
            } else {
                [0x11, 0x22, 0x33, 0xff]
            };
            assert!(
                actual.iter().zip(expected).all(|(a, e)| a.abs_diff(e) <= 2),
                "layout {width}x{height} scale {scale}, pixel ({x}, {y}): {actual:?}, expected {expected:?}"
            );
        }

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
        let mut player = player_retaining_released_import_owners(first, "smi_test.riv", 1);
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
        // different domain stays rejected. Recovery is a fresh import/session.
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
        player = player_retaining_released_import_owners(second, "smi_test.riv", 1);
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
        player = player_retaining_released_import_owners(second, "smi_test.riv", 1);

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
fn embedded_images_redecode_after_renderer_migration_and_reattach() {
    autoreleasepool(|_| {
        let first = renderer(32, 32);
        let mut player = player_retaining_released_import_owners(first, "walle.riv", 0);
        let first_layer = layer(first, 32, 32);
        let drawable = first_layer.nextDrawable().expect("first image drawable");
        let pointer = Retained::as_ptr(&drawable).cast_mut().cast();
        let first_outcome = unsafe {
            render(
                first,
                player,
                operation(NUX_METAL_DRAWABLE_STATE_AVAILABLE, pointer),
                NuxStatus::Ok,
            )
        };
        assert_eq!(
            first_outcome.disposition,
            NUX_RENDERER_DISPOSITION_PRESENTED
        );
        assert_eq!(unsafe { nux_renderer_free(first) }, NuxStatus::Ok);

        let second = renderer(32, 32);
        let second_layer = layer(second, 32, 32);
        let drawable = second_layer
            .nextDrawable()
            .expect("foreign-domain image drawable");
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
        player = player_retaining_released_import_owners(second, "walle.riv", 0);
        let drawable = second_layer
            .nextDrawable()
            .expect("migrated image drawable");
        let pointer = Retained::as_ptr(&drawable).cast_mut().cast();
        let migrated = unsafe {
            render(
                second,
                player,
                operation(NUX_METAL_DRAWABLE_STATE_AVAILABLE, pointer),
                NuxStatus::Ok,
            )
        };
        assert_eq!(migrated.disposition, NUX_RENDERER_DISPOSITION_PRESENTED);
        assert!(
            migrated.draw_calls > 0,
            "embedded image scene must submit draw work"
        );

        let mut control = NuxRendererOutcome::default();
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe { nux_renderer_detach(second, &raw mut control, &raw mut result) },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };
        result = ptr::null_mut();
        assert_eq!(
            unsafe { nux_renderer_reattach(second, 32, 32, &raw mut control, &raw mut result,) },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };
        let replacement_layer = layer(second, 32, 32);
        let drawable = replacement_layer
            .nextDrawable()
            .expect("reattached image drawable");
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
        player = player_retaining_released_import_owners(second, "walle.riv", 0);
        let drawable = replacement_layer
            .nextDrawable()
            .expect("redecoded image drawable");
        let pointer = Retained::as_ptr(&drawable).cast_mut().cast();
        let redecoded = unsafe {
            render(
                second,
                player,
                operation(NUX_METAL_DRAWABLE_STATE_AVAILABLE, pointer),
                NuxStatus::Ok,
            )
        };
        assert_eq!(redecoded.disposition, NUX_RENDERER_DISPOSITION_PRESENTED);
        assert!(redecoded.draw_calls > 0);

        assert_eq!(unsafe { nux_renderer_free(second) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
    });
}

#[test]
fn apple_decoded_cpu_pixels_survive_file_release_domain_reset_and_reattach() {
    autoreleasepool(|_| {
        let first = renderer(64, 64);
        let (mut player, probe) = asset_hook_player(first, "in_band_asset.riv");
        assert_eq!(probe.calls, 1);
        assert_eq!((probe.retains, probe.releases), (1, 1));
        assert_eq!(
            probe.nested_abi, 0,
            "callbacks cannot reenter scalar exports"
        );

        let first_layer = layer(first, 64, 64);
        let drawable = first_layer.nextDrawable().expect("first asset drawable");
        let pointer = Retained::as_ptr(&drawable).cast_mut().cast();
        let first_outcome = unsafe {
            render(
                first,
                player,
                operation(NUX_METAL_DRAWABLE_STATE_AVAILABLE, pointer),
                NuxStatus::Ok,
            )
        };
        assert!(first_outcome.draw_calls > 0);
        assert_eq!(unsafe { nux_renderer_free(first) }, NuxStatus::Ok);

        let second = renderer(64, 64);
        let second_layer = layer(second, 64, 64);
        let drawable = second_layer
            .nextDrawable()
            .expect("foreign domain drawable");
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
        let (replacement_player, replacement_probe) =
            asset_hook_player(second, "in_band_asset.riv");
        player = replacement_player;
        let drawable = second_layer.nextDrawable().expect("reset domain drawable");
        let pointer = Retained::as_ptr(&drawable).cast_mut().cast();
        let reset = unsafe {
            render(
                second,
                player,
                operation(NUX_METAL_DRAWABLE_STATE_AVAILABLE, pointer),
                NuxStatus::Ok,
            )
        };
        assert!(reset.draw_calls > 0);

        let mut control = NuxRendererOutcome::default();
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe { nux_renderer_detach(second, &raw mut control, &raw mut result) },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };
        result = ptr::null_mut();
        assert_eq!(
            unsafe { nux_renderer_reattach(second, 64, 64, &raw mut control, &raw mut result) },
            NuxStatus::Ok
        );
        unsafe { assert_result(result, NuxStatus::Ok) };
        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        let (reattached_player, reattached_probe) = asset_hook_player(second, "in_band_asset.riv");
        player = reattached_player;
        let replacement_layer = layer(second, 64, 64);
        let drawable = replacement_layer
            .nextDrawable()
            .expect("reattached drawable");
        let pointer = Retained::as_ptr(&drawable).cast_mut().cast();
        let reattached = unsafe {
            render(
                second,
                player,
                operation(NUX_METAL_DRAWABLE_STATE_AVAILABLE, pointer),
                NuxStatus::Ok,
            )
        };
        assert!(reattached.draw_calls > 0);
        assert_eq!(probe.calls, 1, "the first exact import decodes once");
        assert_eq!((probe.retains, probe.releases), (1, 1));
        assert_eq!(
            replacement_probe.calls, 1,
            "replacement import decodes once"
        );
        assert_eq!(reattached_probe.calls, 1, "reattached import decodes once");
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

#[cfg(feature = "scripting")]
fn string_view(value: &str) -> NuxStringView {
    NuxStringView {
        data: value.as_ptr().cast(),
        len: value.len(),
    }
}

#[cfg(feature = "scripting")]
fn scripted_asset_import(
    renderer: *mut NuxRenderer,
    bytes: &[u8],
    host: &NuxHostCommandImportConfig,
    probe: &mut AppleDecodeProbe,
) -> *mut NuxFile {
    let hooks = NuxAssetHooks {
        context: std::ptr::from_mut(probe).cast(),
        decode_image: Some(decode_apple_image),
        ..NuxAssetHooks::default()
    };
    let expected = [
        NuxExpectedFileAssetDescriptor {
            ordinal: 0,
            kind: NUX_FILE_ASSET_KIND_SCRIPT,
            has_authored_id: 1,
            authored_id: 0,
            name: string_view("GenericHostChanges"),
            file_extension: string_view("lua"),
            is_embedded: 1,
            has_contents_record: 1,
            ..NuxExpectedFileAssetDescriptor::default()
        },
        NuxExpectedFileAssetDescriptor {
            ordinal: 1,
            kind: NUX_FILE_ASSET_KIND_IMAGE,
            has_authored_id: 1,
            authored_id: 7,
            name: string_view("pixel.png"),
            file_extension: string_view("png"),
            is_embedded: 1,
            has_contents_record: 1,
            required_provider_flags: NUX_FILE_ASSET_PROVIDER_IMAGE_DECODE,
            ..NuxExpectedFileAssetDescriptor::default()
        },
    ];
    let config = NuxFileImportConfig {
        host_commands: host,
        asset_hooks: &hooks,
        expected_assets: expected.as_ptr(),
        expected_asset_count: expected.len(),
        ..NuxFileImportConfig::default()
    };
    let mut file = ptr::null_mut();
    let mut result = ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_file_import_metal(
                renderer,
                bytes.as_ptr(),
                bytes.len(),
                &config,
                &mut file,
                &mut result,
            )
        },
        NuxStatus::Ok
    );
    unsafe { assert_result(result, NuxStatus::Ok) };
    file
}

#[cfg(feature = "scripting")]
fn step_scripted_player(
    player: *mut NuxPlayer,
    pointers: &[NuxPlayerPointerEvent],
    correlation_id: u64,
    elapsed_seconds: f32,
) -> *mut NuxPlayerStepResult {
    let step = NuxPlayerStep {
        pointers: pointers.as_ptr(),
        pointer_count: pointers.len(),
        elapsed_seconds,
        correlation_id,
        ..NuxPlayerStep::default()
    };
    let mut result = ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_step(player, &step, &mut result) },
        NuxStatus::Ok
    );
    result
}

#[cfg(feature = "scripting")]
#[test]
fn configured_script_and_asset_import_hydrates_steps_and_renders_on_metal() {
    autoreleasepool(|_| {
        let bytes = scripted_view_model_asset_fixture(
            br#"
                local bridge = require("bridge")
                return function(context)
                    return {
                        init = function(_self) return true end,
                        performAction = function(_self, _invocation)
                            local root = context:viewModel()
                            if root ~= nil then
                                root.amount.value = 10
                                root.amount.value = 20
                            end
                            bridge.command("performed", nil)
                        end,
                    }
                end
            "#,
        );
        let host = NuxHostCommandImportConfig {
            module_name: string_view("bridge"),
            ..NuxHostCommandImportConfig::default()
        };
        let mut probe = AppleDecodeProbe {
            pixels: Vec::new(),
            calls: 0,
            retains: 0,
            releases: 0,
            nested_abi: NUX_CAPI_ABI_VERSION,
        };
        let renderer = renderer(100, 100);
        let file = scripted_asset_import(renderer, &bytes, &host, &mut probe);
        assert_eq!(probe.calls, 1);
        assert_eq!((probe.retains, probe.releases), (1, 1));
        assert_eq!(probe.nested_abi, 0, "callback reentry is rejected");

        let mut artboard = ptr::null_mut();
        assert_eq!(
            unsafe { nux_artboard_instance_new(file, 0, &mut artboard) },
            NuxStatus::Ok
        );
        let mut view_model = ptr::null_mut();
        assert_eq!(
            unsafe { nux_view_model_instance_new_authored(file, 0, 0, &mut view_model) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { nux_artboard_instance_bind_view_model(artboard, view_model) },
            NuxStatus::Ok
        );
        let mut player = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_player_new_state_machine_named(
                    artboard,
                    string_view("HostCommands"),
                    &mut player,
                )
            },
            NuxStatus::Ok
        );
        let initialized = step_scripted_player(player, &[], 0, 0.0);
        assert_eq!(
            unsafe { nux_player_step_result_free(initialized) },
            NuxStatus::Ok
        );
        let surface = layer(renderer, 100, 100);
        let drawable = surface.nextDrawable().expect("Metal drawable");
        let outcome = unsafe {
            render(
                renderer,
                player,
                operation(
                    NUX_METAL_DRAWABLE_STATE_AVAILABLE,
                    Retained::as_ptr(&drawable).cast_mut().cast(),
                ),
                NuxStatus::Ok,
            )
        };
        assert!(outcome.draw_calls > 0);

        let click = [
            NuxPlayerPointerEvent {
                kind: NUX_PLAYER_POINTER_KIND_DOWN,
                x: 50.0,
                y: 50.0,
                pointer_id: 0,
                timestamp_seconds: 0.0,
            },
            NuxPlayerPointerEvent {
                kind: NUX_PLAYER_POINTER_KIND_UP,
                x: 50.0,
                y: 50.0,
                pointer_id: 0,
                timestamp_seconds: 0.0,
            },
        ];
        let stepped = step_scripted_player(player, &click, 44, 0.016);
        let mut info = NuxPlayerStepInfo::default();
        assert_eq!(
            unsafe { nux_player_step_result_info(stepped, &mut info) },
            NuxStatus::Ok
        );
        assert_eq!(info.host_command_count, 1);
        assert_eq!(info.view_model_change_count, 2);

        assert_eq!(
            unsafe { nux_player_step_result_free(stepped) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { nux_artboard_instance_free(artboard) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { nux_view_model_instance_free(view_model) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
    });
}
