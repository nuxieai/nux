//! Public-interface coverage for trusted Apple product shader registration on
//! empty Metal surfaces.

#![cfg(all(feature = "apple-runtime", any(target_os = "ios", target_os = "macos")))]

use nux_apple_product_extension::nux_product_file_register_shader;
use nux_capi::*;
use std::ptr;

fn result_message(result: *mut NuxCapiResult) -> String {
    if result.is_null() {
        return "missing result".to_owned();
    }
    let mut diagnostic = NuxCapiDiagnosticView::default();
    if unsafe { nux_capi_result_diagnostic(result, &mut diagnostic) } != NuxStatus::Ok {
        return "missing diagnostic".to_owned();
    }
    let bytes = unsafe {
        std::slice::from_raw_parts(diagnostic.message.data.cast::<u8>(), diagnostic.message.len)
    };
    String::from_utf8_lossy(bytes).into_owned()
}

fn metal_renderer() -> *mut NuxRenderer {
    let mut renderer = ptr::null_mut();
    let mut result = ptr::null_mut();
    assert_eq!(
        unsafe { nux_renderer_new_metal(1, 1, &mut renderer, &mut result) },
        NuxStatus::Ok
    );
    assert_eq!(unsafe { nux_capi_result_free(result) }, NuxStatus::Ok);
    assert!(!renderer.is_null());
    renderer
}

fn minimal_rstb_envelope() -> Vec<u8> {
    let source = b"minimal";
    let mut payload = vec![0];
    payload.extend_from_slice(&0x5253_5442u32.to_le_bytes());
    payload.extend_from_slice(&4u16.to_le_bytes());
    payload.extend_from_slice(&[1, 0, 2]);
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.extend_from_slice(&(source.len() as u32).to_le_bytes());
    payload.extend_from_slice(source);
    payload
}

#[test]
fn product_file_register_shader_validates_arguments_and_registers_on_empty_metal_surface() {
    let renderer = metal_renderer();
    let mut file = ptr::null_mut();
    let mut result = ptr::null_mut();
    assert_eq!(
        unsafe { nux_file_new_empty_metal(renderer, 32.0, 32.0, &mut file, &mut result) },
        NuxStatus::Ok,
        "{}",
        result_message(result)
    );
    unsafe { nux_capi_result_free(result) };

    let scene_name = NuxStringView {
        data: b"scene".as_ptr().cast(),
        len: 5,
    };
    let valid_rstb = minimal_rstb_envelope();
    let bad_rstb = [0u8, b'N', b'O', b'P', b'E'];

    assert_eq!(
        unsafe {
            nux_product_file_register_shader(
                ptr::null_mut(),
                scene_name,
                valid_rstb.as_ptr(),
                valid_rstb.len(),
            )
        },
        NuxStatus::NullArgument
    );
    assert_eq!(
        unsafe {
            nux_product_file_register_shader(file, scene_name, bad_rstb.as_ptr(), bad_rstb.len())
        },
        NuxStatus::ImportError
    );
    assert_eq!(
        unsafe {
            nux_product_file_register_shader(
                file,
                scene_name,
                valid_rstb.as_ptr(),
                valid_rstb.len(),
            )
        },
        NuxStatus::Ok
    );

    // Updating the same shader name in-place succeeds cleanly.
    assert_eq!(
        unsafe {
            nux_product_file_register_shader(
                file,
                scene_name,
                valid_rstb.as_ptr(),
                valid_rstb.len(),
            )
        },
        NuxStatus::Ok
    );

    unsafe {
        nux_file_free(file);
        nux_renderer_free(renderer);
    }
}
