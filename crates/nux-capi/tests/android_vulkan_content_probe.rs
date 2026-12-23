//! Android Vulkan C-API empty-surface content-rendering probe.
#![cfg(feature = "android-vulkan")]

use std::ffi::c_void;
use std::ptr;

use nux_capi::*;

fn live_vulkan_test_required() -> bool {
    std::env::var_os("NUXIE_REQUIRE_LIVE_VULKAN_TESTS").as_deref()
        == Some(std::ffi::OsStr::new("1"))
}

struct MountRectContext {
    bytes: Vec<u8>,
    applied: bool,
}

unsafe extern "C" fn mount_rect_drive(
    context: *mut c_void,
    round: *const NuxPlayerDriverRound,
    writer: *mut NuxSceneWriter,
) -> NuxStatus {
    let state = unsafe { &mut *context.cast::<MountRectContext>() };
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
    assert_eq!(outcome.created_count, 5);
    NuxStatus::Ok
}

#[test]
fn command_built_content_renders_through_android_vulkan() {
    unsafe {
        let mut renderer = ptr::null_mut();
        let mut result = ptr::null_mut();
        let status = nux_renderer_new_android_vulkan(64, 32, &mut renderer, &mut result);
        nux_capi_result_free(result);
        if status != NuxStatus::Ok {
            assert!(
                !live_vulkan_test_required(),
                "Vulkan unavailable: {status:?}"
            );
            return;
        }

        let mut file = ptr::null_mut();
        result = ptr::null_mut();
        assert_eq!(
            nux_file_new_empty_android_vulkan(renderer, 64.0, 32.0, &mut file, &mut result),
            NuxStatus::Ok
        );
        nux_capi_result_free(result);

        let mut artboard = ptr::null_mut();
        assert_eq!(
            nux_artboard_instance_new(file, 0, &mut artboard),
            NuxStatus::Ok
        );
        let mut player = ptr::null_mut();
        assert_eq!(nux_player_new_static(artboard, &mut player), NuxStatus::Ok);

        // Mount an authored solid-red rectangle (32x16 centered in the 64x32 artboard)
        // over a distinct clear color (0xFF11_2233) so both background and drawn
        // geometry are verified in the live Vulkan CPU export.
        let mut mount = MountRectContext {
            bytes: runtime_test_support::nxcb_wire::solid_rect_batch(
                NUX_SCENE_COMMAND_SCHEMA_DIGEST,
                32.0,
                16.0,
                0xFFFF_0000,
            ),
            applied: false,
        };
        let driver = NuxPlayerDriver {
            struct_size: std::mem::size_of::<NuxPlayerDriver>() as u32,
            context: ptr::from_mut(&mut mount).cast(),
            drive: Some(mount_rect_drive),
            release: None,
        };
        assert_eq!(nux_player_driver_set(player, &driver), NuxStatus::Ok);

        let step = NuxPlayerStep {
            struct_size: std::mem::size_of::<NuxPlayerStep>() as u32,
            elapsed_seconds: 0.016,
            ..std::mem::zeroed()
        };
        let mut stepped = ptr::null_mut();
        assert_eq!(nux_player_step(player, &step, &mut stepped), NuxStatus::Ok);
        assert_eq!(nux_player_step_result_free(stepped), NuxStatus::Ok);
        assert_eq!(nux_player_driver_clear(player), NuxStatus::Ok);
        assert!(mount.applied);

        let mut frame = ptr::null_mut();
        result = ptr::null_mut();
        assert_eq!(
            nux_renderer_android_vulkan_render_player(
                renderer,
                player,
                0xFF11_2233,
                NUX_ANDROID_VULKAN_RENDERER_FIT_NONE,
                0.0,
                &mut frame,
                &mut result,
            ),
            NuxStatus::Ok
        );
        nux_capi_result_free(result);
        let len = nux_android_vulkan_frame_len(frame);
        assert_eq!(len, 64 * 32 * 4);
        let pixels = std::slice::from_raw_parts(nux_android_vulkan_frame_data(frame), len);
        let clear_px = [0x11u8, 0x22, 0x33, 0xff];
        let red_pixels = pixels
            .chunks_exact(4)
            .filter(|p| p[0] >= 240 && p[1] <= 15 && p[2] <= 15 && p[3] >= 250)
            .count();
        let clear_pixels = pixels.chunks_exact(4).filter(|p| *p == clear_px).count();
        assert!(
            red_pixels >= 200,
            "expected drawn red rectangle pixels, got {red_pixels}"
        );
        assert!(
            clear_pixels >= 200,
            "expected surrounding clear-color pixels, got {clear_pixels}"
        );
        let pixel = |x: usize, y: usize| &pixels[(y * 64 + x) * 4..][..4];
        let top_left = pixel(16, 8);
        assert!(
            top_left[0] >= 240 && top_left[1] <= 15 && top_left[2] <= 15 && top_left[3] >= 250,
            "expected top-row-first red fill at (16, 8), got {top_left:?}"
        );
        assert_eq!(
            pixel(16, 24),
            &clear_px,
            "vertically mirrored pixel (16, 24) must remain clear color (frame vertically inverted?)"
        );
        assert_eq!(
            pixel(48, 8),
            &clear_px,
            "horizontally mirrored pixel (48, 8) must remain clear color"
        );
        assert_eq!(nux_android_vulkan_frame_free(frame), NuxStatus::Ok);

        assert_eq!(nux_player_free(player), NuxStatus::Ok);
        assert_eq!(nux_artboard_instance_free(artboard), NuxStatus::Ok);
        assert_eq!(nux_file_free(file), NuxStatus::Ok);
        assert_eq!(nux_renderer_android_vulkan_free(renderer), NuxStatus::Ok);
    }
}
