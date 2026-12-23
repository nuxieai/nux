//! Android Vulkan C-API empty-surface rendering probe.
#![cfg(feature = "android-vulkan")]

use std::ptr;

use nux_capi::*;

fn live_vulkan_test_required() -> bool {
    std::env::var_os("NUXIE_REQUIRE_LIVE_VULKAN_TESTS").as_deref()
        == Some(std::ffi::OsStr::new("1"))
}

#[test]
fn empty_surface_renders_clear_color_through_android_vulkan() {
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

        let step = NuxPlayerStep {
            struct_size: std::mem::size_of::<NuxPlayerStep>() as u32,
            elapsed_seconds: 0.016,
            ..std::mem::zeroed()
        };
        let mut stepped = ptr::null_mut();
        assert_eq!(nux_player_step(player, &step, &mut stepped), NuxStatus::Ok);
        nux_player_step_result_free(stepped);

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
        assert_eq!(&pixels[..4], &[0x11, 0x22, 0x33, 0xff]);
        assert_eq!(nux_android_vulkan_frame_free(frame), NuxStatus::Ok);

        assert_eq!(nux_player_free(player), NuxStatus::Ok);
        assert_eq!(nux_artboard_instance_free(artboard), NuxStatus::Ok);
        assert_eq!(nux_file_free(file), NuxStatus::Ok);
        assert_eq!(nux_renderer_android_vulkan_free(renderer), NuxStatus::Ok);
    }
}
