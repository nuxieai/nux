#![allow(
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    reason = "FFI integration fixtures use bounded test counters and literal CString values"
)]

use nux_capi::{
    NUX_CAPI_ABI_VERSION, NUX_FILE_ASSET_KIND_IMAGE, NUX_FILE_ASSET_PROVIDER_IMAGE_DECODE,
    NuxArtboardInstance, NuxFile, NuxFileAssetDescriptorView, NuxRenderCallbacks, NuxRuntimeInfo,
    NuxStateMachineInstance, NuxStatus, NuxStringView, NuxViewModelInstance,
    nux_artboard_instance_advance, nux_artboard_instance_bind_view_model,
    nux_artboard_instance_draw, nux_artboard_instance_free, nux_artboard_instance_new,
    nux_capi_abi_version, nux_capi_require_abi, nux_capi_runtime_info,
    nux_file_artboard_animation_count, nux_file_artboard_count, nux_file_artboard_name,
    nux_file_artboard_state_machine_count, nux_file_artboard_state_machine_name,
    nux_file_asset_count, nux_file_asset_descriptor, nux_file_free, nux_file_import,
    nux_state_machine_instance_advance, nux_state_machine_instance_fire_trigger,
    nux_state_machine_instance_free, nux_state_machine_instance_new,
    nux_state_machine_instance_new_default, nux_state_machine_instance_pointer_down,
    nux_state_machine_instance_pointer_move, nux_state_machine_instance_pointer_up,
    nux_state_machine_instance_set_bool, nux_state_machine_instance_set_number,
    nux_view_model_instance_free, nux_view_model_instance_new_default,
    nux_view_model_instance_new_instance, nux_view_model_instance_set_bool,
    nux_view_model_instance_set_number, nux_view_model_instance_set_string,
};
use std::ffi::{CString, c_void};
use std::path::PathBuf;

fn fixture_bytes(name: &str) -> Vec<u8> {
    let fixture = PathBuf::from(
        std::env::var_os("NUX_RUNTIME_DIR")
            .or_else(|| std::env::var_os("RIVE_RUNTIME_DIR"))
            .unwrap_or_else(|| "/Users/levi/dev/oss/rive-runtime".into()),
    )
    .join("tests/unit_tests/assets")
    .join(name);
    std::fs::read(&fixture).expect("read fixture")
}

fn import_fixture(name: &str) -> *mut NuxFile {
    import_fixture_with_callbacks(name, &NuxRenderCallbacks::default())
}

fn import_fixture_with_callbacks(name: &str, callbacks: &NuxRenderCallbacks) -> *mut NuxFile {
    let bytes = fixture_bytes(name);
    let mut file: *mut NuxFile = std::ptr::null_mut();
    let status = unsafe { nux_file_import(bytes.as_ptr(), bytes.len(), callbacks, &mut file) };
    assert_eq!(status, NuxStatus::Ok);
    assert!(!file.is_null());
    file
}

fn string_view_to_owned(view: NuxStringView) -> String {
    assert!(!view.data.is_null());
    let bytes = unsafe { std::slice::from_raw_parts(view.data.cast::<u8>(), view.len) };
    std::str::from_utf8(bytes).expect("utf8 name").to_owned()
}

#[test]
fn c_api_negotiates_an_exact_abi_and_reports_build_identity() {
    assert_eq!(unsafe { nux_capi_abi_version() }, NUX_CAPI_ABI_VERSION);
    assert_eq!(
        unsafe { nux_capi_require_abi(NUX_CAPI_ABI_VERSION) },
        NuxStatus::Ok
    );
    assert_eq!(
        unsafe { nux_capi_require_abi(NUX_CAPI_ABI_VERSION + 1) },
        NuxStatus::AbiMismatch
    );

    let mut info = NuxRuntimeInfo::default();
    assert_eq!(unsafe { nux_capi_runtime_info(&mut info) }, NuxStatus::Ok);
    assert_eq!(info.abi_version, NUX_CAPI_ABI_VERSION);
    assert_eq!(
        string_view_to_owned(info.runtime_version),
        env!("CARGO_PKG_VERSION")
    );
    assert!(!string_view_to_owned(info.source_revision).is_empty());

    assert_eq!(
        unsafe { nux_capi_runtime_info(std::ptr::null_mut()) },
        NuxStatus::NullArgument
    );
}

#[test]
fn c_api_imports_file_and_exposes_artboard_metadata() {
    let bytes = fixture_bytes("shapetest.riv");
    let callbacks = NuxRenderCallbacks::default();
    let mut file: *mut NuxFile = std::ptr::null_mut();
    let status = unsafe { nux_file_import(bytes.as_ptr(), bytes.len(), &callbacks, &mut file) };
    assert_eq!(status, NuxStatus::Ok);
    assert!(!file.is_null());

    let mut artboard_count = 0;
    assert_eq!(
        unsafe { nux_file_artboard_count(file, &mut artboard_count) },
        NuxStatus::Ok
    );
    assert_eq!(artboard_count, 1);

    let mut name = NuxStringView {
        data: std::ptr::null(),
        len: 0,
    };
    let status = unsafe { nux_file_artboard_name(file, 0, &mut name) };
    assert_eq!(status, NuxStatus::Ok);
    assert!(!name.data.is_null());
    let name_bytes = unsafe { std::slice::from_raw_parts(name.data.cast::<u8>(), name.len) };
    assert_eq!(std::str::from_utf8(name_bytes).unwrap(), "New Artboard");

    let mut animation_count = usize::MAX;
    let status = unsafe { nux_file_artboard_animation_count(file, 0, &mut animation_count) };
    assert_eq!(status, NuxStatus::Ok);
    assert_ne!(animation_count, usize::MAX);

    let mut state_machine_count = usize::MAX;
    let status =
        unsafe { nux_file_artboard_state_machine_count(file, 0, &mut state_machine_count) };
    assert_eq!(status, NuxStatus::Ok);
    assert_ne!(state_machine_count, usize::MAX);

    let missing = unsafe { nux_file_artboard_name(file, 99, &mut name) };
    assert_eq!(missing, NuxStatus::NotFound);

    unsafe {
        nux_file_free(file);
    }
}

#[test]
fn c_api_exposes_the_exact_dense_file_asset_catalog() {
    let file = import_fixture("in_band_asset.riv");
    let mut count = usize::MAX;
    assert_eq!(
        unsafe { nux_file_asset_count(file, &mut count) },
        NuxStatus::Ok
    );
    assert_eq!(count, 1);

    let mut descriptor = NuxFileAssetDescriptorView::default();
    assert_eq!(
        unsafe { nux_file_asset_descriptor(file, 0, &mut descriptor) },
        NuxStatus::Ok
    );
    assert_eq!(descriptor.ordinal, 0);
    assert_eq!(descriptor.kind, NUX_FILE_ASSET_KIND_IMAGE);
    assert_eq!(descriptor.has_authored_id, 1);
    assert_eq!(descriptor.authored_id, 45_022);
    assert_eq!(string_view_to_owned(descriptor.name), "1x1.png");
    assert_eq!(string_view_to_owned(descriptor.file_extension), "png");
    assert_eq!(descriptor.is_embedded, 1);
    assert_eq!(descriptor.has_contents_record, 1);
    assert_eq!(
        descriptor.required_provider_flags,
        NUX_FILE_ASSET_PROVIDER_IMAGE_DECODE
    );
    assert_eq!(
        unsafe { nux_file_asset_descriptor(file, 1, &mut descriptor) },
        NuxStatus::NotFound
    );
    assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
}

#[test]
fn c_api_rejects_null_arguments_without_writing_handles() {
    let bytes = fixture_bytes("shapetest.riv");
    let callbacks = NuxRenderCallbacks::default();
    let status = unsafe {
        nux_file_import(
            bytes.as_ptr(),
            bytes.len(),
            &callbacks,
            std::ptr::null_mut(),
        )
    };
    assert_eq!(status, NuxStatus::NullArgument);

    let mut file: *mut NuxFile = std::ptr::dangling_mut();
    let status = unsafe { nux_file_import(std::ptr::null(), bytes.len(), &callbacks, &mut file) };
    assert_eq!(status, NuxStatus::NullArgument);
    assert!(file.is_null());
}

const SMI_FIXTURE: &str = "smi_test.riv";
/// Artboard index of "artboard to nest", whose default state machine has
/// bool/number/trigger inputs named "bool", "num", and "trig".
const SMI_INPUT_ARTBOARD: usize = 1;

#[test]
fn c_api_runs_embed_loop_with_state_machine_inputs() {
    let file = import_fixture(SMI_FIXTURE);

    let mut state_machine_count = 0usize;
    let status = unsafe {
        nux_file_artboard_state_machine_count(file, SMI_INPUT_ARTBOARD, &mut state_machine_count)
    };
    assert_eq!(status, NuxStatus::Ok);
    assert!(state_machine_count >= 1);

    let mut name = NuxStringView::default();
    let status =
        unsafe { nux_file_artboard_state_machine_name(file, SMI_INPUT_ARTBOARD, 0, &mut name) };
    assert_eq!(status, NuxStatus::Ok);
    assert_eq!(string_view_to_owned(name), "State Machine 1");
    let status =
        unsafe { nux_file_artboard_state_machine_name(file, SMI_INPUT_ARTBOARD, 99, &mut name) };
    assert_eq!(status, NuxStatus::NotFound);

    let mut instance: *mut NuxArtboardInstance = std::ptr::null_mut();
    let status = unsafe { nux_artboard_instance_new(file, SMI_INPUT_ARTBOARD, &mut instance) };
    assert_eq!(status, NuxStatus::Ok);
    assert!(!instance.is_null());

    let mut state_machine: *mut NuxStateMachineInstance = std::ptr::null_mut();
    let status = unsafe { nux_state_machine_instance_new_default(instance, &mut state_machine) };
    assert_eq!(status, NuxStatus::Ok);
    assert!(!state_machine.is_null());

    let bool_name = CString::new("bool").unwrap();
    let num_name = CString::new("num").unwrap();
    let trig_name = CString::new("trig").unwrap();
    let missing_name = CString::new("nope").unwrap();

    let status =
        unsafe { nux_state_machine_instance_set_bool(state_machine, bool_name.as_ptr(), true) };
    assert_eq!(status, NuxStatus::Ok);
    let status =
        unsafe { nux_state_machine_instance_set_number(state_machine, num_name.as_ptr(), 42.0) };
    assert_eq!(status, NuxStatus::Ok);
    let status =
        unsafe { nux_state_machine_instance_fire_trigger(state_machine, trig_name.as_ptr()) };
    assert_eq!(status, NuxStatus::Ok);

    // Missing input name vs. wrong input kind report distinct statuses.
    let status =
        unsafe { nux_state_machine_instance_set_bool(state_machine, missing_name.as_ptr(), true) };
    assert_eq!(status, NuxStatus::NotFound);
    let status =
        unsafe { nux_state_machine_instance_set_number(state_machine, bool_name.as_ptr(), 1.0) };
    assert_eq!(status, NuxStatus::InvalidArgument);

    let mut changed = false;
    let status =
        unsafe { nux_state_machine_instance_advance(instance, state_machine, 0.016, &mut changed) };
    assert_eq!(status, NuxStatus::Ok);
    // The advance out-param is optional.
    let status = unsafe {
        nux_state_machine_instance_advance(instance, state_machine, 0.016, std::ptr::null_mut())
    };
    assert_eq!(status, NuxStatus::Ok);

    unsafe {
        nux_state_machine_instance_free(state_machine);
        nux_artboard_instance_free(instance);
        nux_file_free(file);
    }
}

#[test]
fn c_api_state_machine_instance_by_index_and_missing_index() {
    let file = import_fixture(SMI_FIXTURE);
    let mut instance: *mut NuxArtboardInstance = std::ptr::null_mut();
    let status = unsafe { nux_artboard_instance_new(file, SMI_INPUT_ARTBOARD, &mut instance) };
    assert_eq!(status, NuxStatus::Ok);

    let mut state_machine: *mut NuxStateMachineInstance = std::ptr::null_mut();
    let status = unsafe { nux_state_machine_instance_new(instance, 0, &mut state_machine) };
    assert_eq!(status, NuxStatus::Ok);
    assert!(!state_machine.is_null());
    unsafe { nux_state_machine_instance_free(state_machine) };

    let status = unsafe { nux_state_machine_instance_new(instance, 99, &mut state_machine) };
    assert_eq!(status, NuxStatus::NotFound);
    assert!(state_machine.is_null());

    unsafe {
        nux_artboard_instance_free(instance);
        nux_file_free(file);
    }
}

#[derive(Default)]
struct RenderCounters {
    next_handle: u64,
    made: usize,
    released: usize,
    image_decode_attempts: usize,
    draw_images: usize,
    paint_colors: usize,
    draw_paths: usize,
    saves: usize,
    restores: usize,
    transforms: usize,
}

unsafe fn counters<'a>(user_data: *mut c_void) -> &'a mut RenderCounters {
    unsafe { &mut *user_data.cast::<RenderCounters>() }
}

unsafe extern "C" fn counting_make_render_path(
    user_data: *mut c_void,
    path: *const nux_capi::NuxRawPathView,
    _fill_rule: u8,
) -> u64 {
    assert!(!path.is_null());
    let counters = unsafe { counters(user_data) };
    counters.made += 1;
    counters.next_handle += 1;
    counters.next_handle
}

unsafe extern "C" fn counting_make_handle(user_data: *mut c_void) -> u64 {
    let counters = unsafe { counters(user_data) };
    counters.made += 1;
    counters.next_handle += 1;
    counters.next_handle
}

unsafe extern "C" fn counting_release(user_data: *mut c_void, handle: u64) {
    assert_ne!(handle, 0);
    let counters = unsafe { counters(user_data) };
    counters.released += 1;
}

unsafe extern "C" fn counting_paint_color(user_data: *mut c_void, paint: u64, _color: u32) {
    assert_ne!(paint, 0);
    let counters = unsafe { counters(user_data) };
    counters.paint_colors += 1;
}

unsafe extern "C" fn counting_draw_path(user_data: *mut c_void, path: u64, paint: u64) {
    assert_ne!(path, 0);
    assert_ne!(paint, 0);
    let counters = unsafe { counters(user_data) };
    counters.draw_paths += 1;
}

unsafe extern "C" fn counting_save(user_data: *mut c_void) {
    unsafe { counters(user_data) }.saves += 1;
}

unsafe extern "C" fn counting_restore(user_data: *mut c_void) {
    unsafe { counters(user_data) }.restores += 1;
}

unsafe extern "C" fn counting_transform(user_data: *mut c_void, transform: *const f32) {
    assert!(!transform.is_null());
    unsafe { counters(user_data) }.transforms += 1;
}

unsafe extern "C" fn fail_first_decode_image(
    user_data: *mut c_void,
    bytes: *const u8,
    len: usize,
    out_width: *mut u32,
    out_height: *mut u32,
) -> u64 {
    assert!(!bytes.is_null());
    assert!(len > 0);
    assert!(!out_width.is_null());
    assert!(!out_height.is_null());
    let counters = unsafe { counters(user_data) };
    counters.image_decode_attempts += 1;
    if counters.image_decode_attempts == 1 {
        return 0;
    }
    unsafe {
        *out_width = 4;
        *out_height = 2;
    }
    counters.made += 1;
    counters.next_handle += 1;
    counters.next_handle
}

unsafe extern "C" fn counting_draw_image(
    user_data: *mut c_void,
    image: u64,
    _sampler: nux_capi::NuxImageSampler,
    _blend_mode: u8,
    _opacity: f32,
) {
    assert_ne!(image, 0);
    unsafe { counters(user_data) }.draw_images += 1;
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn counting_draw_image_mesh(
    user_data: *mut c_void,
    image: u64,
    _sampler: nux_capi::NuxImageSampler,
    _vertices: u64,
    _uv_coords: u64,
    _indices: u64,
    _vertex_count: u32,
    _index_count: u32,
    _blend_mode: u8,
    _opacity: f32,
) {
    assert_ne!(image, 0);
    unsafe { counters(user_data) }.draw_images += 1;
}

#[test]
fn c_api_draw_forwards_render_calls_to_vtable() {
    let mut counters_data = RenderCounters::default();
    let callbacks = NuxRenderCallbacks {
        user_data: (&mut counters_data as *mut RenderCounters).cast::<c_void>(),
        make_render_path: Some(counting_make_render_path),
        make_empty_render_path: Some(counting_make_handle),
        make_render_paint: Some(counting_make_handle),
        release_render_path: Some(counting_release),
        release_render_paint: Some(counting_release),
        release_render_shader: Some(counting_release),
        render_paint_color: Some(counting_paint_color),
        draw_path: Some(counting_draw_path),
        save: Some(counting_save),
        restore: Some(counting_restore),
        transform: Some(counting_transform),
        ..NuxRenderCallbacks::default()
    };
    let file = import_fixture_with_callbacks(SMI_FIXTURE, &callbacks);
    let mut instance: *mut NuxArtboardInstance = std::ptr::null_mut();
    let status = unsafe { nux_artboard_instance_new(file, SMI_INPUT_ARTBOARD, &mut instance) };
    assert_eq!(status, NuxStatus::Ok);
    let status = unsafe { nux_artboard_instance_advance(instance, 0.0, std::ptr::null_mut()) };
    assert_eq!(status, NuxStatus::Ok);

    let status = unsafe { nux_artboard_instance_draw(instance) };
    assert_eq!(status, NuxStatus::Ok);

    assert!(counters_data.draw_paths > 0, "expected draw_path calls");
    assert!(counters_data.paint_colors > 0, "expected paint color calls");
    assert!(counters_data.saves > 0);
    assert_eq!(counters_data.saves, counters_data.restores);
    assert!(counters_data.transforms > 0);
    assert!(counters_data.made > 0);
    assert!(
        counters_data.made > counters_data.released,
        "the Artboard occurrence retains its live renderer members"
    );

    unsafe {
        nux_artboard_instance_free(instance);
        assert!(
            counters_data.made >= counters_data.released,
            "releasing an artboard occurrence must not over-release render objects"
        );
        nux_file_free(file);
        assert_eq!(
            counters_data.made, counters_data.released,
            "every created render object must be released exactly once"
        );
    }
}

#[test]
fn c_api_draw_with_empty_vtable_behaves_like_null_renderer() {
    let file = import_fixture(SMI_FIXTURE);
    let mut instance: *mut NuxArtboardInstance = std::ptr::null_mut();
    let status = unsafe { nux_artboard_instance_new(file, SMI_INPUT_ARTBOARD, &mut instance) };
    assert_eq!(status, NuxStatus::Ok);

    let status = unsafe { nux_artboard_instance_draw(instance) };
    assert_eq!(status, NuxStatus::Ok);

    unsafe {
        nux_artboard_instance_free(instance);
        nux_file_free(file);
    }
}

#[test]
fn c_api_retained_draw_reuses_and_releases_render_handles() {
    let mut counters_data = RenderCounters::default();
    let callbacks = NuxRenderCallbacks {
        user_data: (&mut counters_data as *mut RenderCounters).cast::<c_void>(),
        make_render_path: Some(counting_make_render_path),
        make_empty_render_path: Some(counting_make_handle),
        make_render_paint: Some(counting_make_handle),
        release_render_path: Some(counting_release),
        release_render_paint: Some(counting_release),
        release_render_shader: Some(counting_release),
        draw_path: Some(counting_draw_path),
        ..NuxRenderCallbacks::default()
    };
    let file = import_fixture_with_callbacks(SMI_FIXTURE, &callbacks);
    let mut instance: *mut NuxArtboardInstance = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_artboard_instance_new(file, SMI_INPUT_ARTBOARD, &mut instance) },
        NuxStatus::Ok
    );
    assert_eq!(
        unsafe { nux_artboard_instance_draw(instance) },
        NuxStatus::Ok
    );
    let made_after_first_draw = counters_data.made;
    let released_after_first_draw = counters_data.released;
    assert!(made_after_first_draw > 0);
    assert_eq!(
        unsafe { nux_artboard_instance_draw(instance) },
        NuxStatus::Ok
    );
    assert_eq!(counters_data.made, made_after_first_draw);
    assert_eq!(counters_data.released, released_after_first_draw);

    unsafe {
        nux_artboard_instance_free(instance);
        nux_file_free(file);
        assert_eq!(counters_data.released, counters_data.made);
    }
}

#[test]
fn c_api_instance_functions_reject_null_arguments() {
    let file = import_fixture(SMI_FIXTURE);

    let status =
        unsafe { nux_artboard_instance_new(file, SMI_INPUT_ARTBOARD, std::ptr::null_mut()) };
    assert_eq!(status, NuxStatus::NullArgument);

    let mut instance: *mut NuxArtboardInstance = std::ptr::dangling_mut();
    let status = unsafe { nux_artboard_instance_new(std::ptr::null(), 0, &mut instance) };
    assert_eq!(status, NuxStatus::NullArgument);
    assert!(instance.is_null());

    let status = unsafe { nux_artboard_instance_new(file, 99, &mut instance) };
    assert_eq!(status, NuxStatus::NotFound);
    assert!(instance.is_null());

    let status =
        unsafe { nux_artboard_instance_advance(std::ptr::null_mut(), 0.0, std::ptr::null_mut()) };
    assert_eq!(status, NuxStatus::NullArgument);

    let status = unsafe { nux_artboard_instance_draw(std::ptr::null_mut()) };
    assert_eq!(status, NuxStatus::NullArgument);

    let mut state_machine: *mut NuxStateMachineInstance = std::ptr::dangling_mut();
    let status =
        unsafe { nux_state_machine_instance_new(std::ptr::null_mut(), 0, &mut state_machine) };
    assert_eq!(status, NuxStatus::NullArgument);
    assert!(state_machine.is_null());

    let name = CString::new("bool").unwrap();
    let status =
        unsafe { nux_state_machine_instance_set_bool(std::ptr::null_mut(), name.as_ptr(), true) };
    assert_eq!(status, NuxStatus::NullArgument);

    unsafe {
        nux_file_free(file);
    }
}

#[test]
fn c_api_pointer_events_dispatch_through_state_machine() {
    let file = import_fixture(SMI_FIXTURE);
    let mut instance: *mut NuxArtboardInstance = std::ptr::null_mut();
    let status = unsafe { nux_artboard_instance_new(file, SMI_INPUT_ARTBOARD, &mut instance) };
    assert_eq!(status, NuxStatus::Ok);

    let mut state_machine: *mut NuxStateMachineInstance = std::ptr::null_mut();
    let status = unsafe { nux_state_machine_instance_new_default(instance, &mut state_machine) };
    assert_eq!(status, NuxStatus::Ok);

    // Settle the state machine before delivering input, mirroring an embed
    // loop's first frame.
    let status = unsafe {
        nux_state_machine_instance_advance(instance, state_machine, 0.016, std::ptr::null_mut())
    };
    assert_eq!(status, NuxStatus::Ok);

    // out_hit is optional and must always be (re)initialized when provided.
    let mut hit = true;
    let status = unsafe {
        nux_state_machine_instance_pointer_down(instance, state_machine, 10.0, 10.0, &mut hit)
    };
    assert_eq!(status, NuxStatus::Ok);
    // This artboard has no listeners, so nothing is hit.
    assert!(!hit);

    let status = unsafe {
        nux_state_machine_instance_pointer_move(
            instance,
            state_machine,
            12.0,
            12.0,
            std::ptr::null_mut(),
        )
    };
    assert_eq!(status, NuxStatus::Ok);

    let mut hit = true;
    let status = unsafe {
        nux_state_machine_instance_pointer_up(instance, state_machine, 12.0, 12.0, &mut hit)
    };
    assert_eq!(status, NuxStatus::Ok);
    assert!(!hit);

    // The state machine still advances cleanly after pointer traffic.
    let status = unsafe {
        nux_state_machine_instance_advance(instance, state_machine, 0.016, std::ptr::null_mut())
    };
    assert_eq!(status, NuxStatus::Ok);

    unsafe {
        nux_state_machine_instance_free(state_machine);
        nux_artboard_instance_free(instance);
        nux_file_free(file);
    }
}

#[test]
fn c_api_pointer_events_reject_null_arguments() {
    let file = import_fixture(SMI_FIXTURE);
    let mut instance: *mut NuxArtboardInstance = std::ptr::null_mut();
    let status = unsafe { nux_artboard_instance_new(file, SMI_INPUT_ARTBOARD, &mut instance) };
    assert_eq!(status, NuxStatus::Ok);
    let mut state_machine: *mut NuxStateMachineInstance = std::ptr::null_mut();
    let status = unsafe { nux_state_machine_instance_new_default(instance, &mut state_machine) };
    assert_eq!(status, NuxStatus::Ok);

    let mut hit = true;
    let status = unsafe {
        nux_state_machine_instance_pointer_down(
            std::ptr::null_mut(),
            state_machine,
            0.0,
            0.0,
            &mut hit,
        )
    };
    assert_eq!(status, NuxStatus::NullArgument);
    assert!(!hit, "out_hit must be reset even on error");

    let status = unsafe {
        nux_state_machine_instance_pointer_move(
            instance,
            std::ptr::null_mut(),
            0.0,
            0.0,
            std::ptr::null_mut(),
        )
    };
    assert_eq!(status, NuxStatus::NullArgument);

    let status = unsafe {
        nux_state_machine_instance_pointer_up(
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0.0,
            0.0,
            std::ptr::null_mut(),
        )
    };
    assert_eq!(status, NuxStatus::NullArgument);

    unsafe {
        nux_state_machine_instance_free(state_machine);
        nux_artboard_instance_free(instance);
        nux_file_free(file);
    }
}

/// Panic firewall coverage: every `extern "C"` entry point in the crate must
/// route its body through a recognized guard so a panic can never unwind into C.
/// This scans the source so a newly added export cannot silently skip the
/// firewall. (The behavioral half — a deliberately panicking path returning
/// the error status in debug — lives in the crate's `firewall_tests` module.)
#[test]
fn every_extern_c_export_is_panic_firewalled() {
    const FIREWALL_PREFIXES: &[&str] = &[
        "ffi_guard(",
        "ffi_guard_with_handle_result(",
        "ffi_guard_with_player_step_result(",
    ];
    let source = include_str!("../src/lib.rs");

    let mut checked = 0usize;
    for (index, _) in source.match_indices("pub unsafe extern \"C\" fn ") {
        let rest = &source[index..];
        let body_start = rest.find('{').expect("extern fn has a body");
        let body = rest[body_start + 1..].trim_start();
        let name_end = rest.find('(').expect("extern fn has parameters");
        let name = &rest["pub unsafe extern \"C\" fn ".len()..name_end];
        assert!(
            FIREWALL_PREFIXES
                .iter()
                .any(|prefix| body.starts_with(prefix)),
            "extern \"C\" fn `{name}` does not open with a recognized panic firewall"
        );
        checked += 1;
    }
    assert!(
        checked >= 18,
        "expected to scan all extern C exports, found only {checked}"
    );
}

/// External databind fixture whose artboard 0 binds a shape to the view model's
/// `num` number property, so a set changes the drawn geometry.
const VM_FIXTURE: &str = "data_binding_test_2.riv";

#[derive(Default)]
struct GeometryProbe {
    next_handle: u64,
    /// Position-weighted checksum of every geometry/paint float observed while
    /// drawing, so any change to the rendered output surfaces as a new value.
    checksum: f64,
    samples: u64,
    draw_paths: usize,
}

impl GeometryProbe {
    fn mix(&mut self, value: f64) {
        self.samples += 1;
        self.checksum += value * (self.samples as f64);
    }
}

unsafe fn probe<'a>(user_data: *mut c_void) -> &'a mut GeometryProbe {
    unsafe { &mut *user_data.cast::<GeometryProbe>() }
}

unsafe extern "C" fn probe_make_render_path(
    user_data: *mut c_void,
    path: *const nux_capi::NuxRawPathView,
    fill_rule: u8,
) -> u64 {
    let probe = unsafe { probe(user_data) };
    let view = unsafe { &*path };
    probe.mix(f64::from(fill_rule));
    if view.point_count != 0 {
        let points = unsafe { std::slice::from_raw_parts(view.points, view.point_count * 2) };
        for value in points {
            probe.mix(f64::from(*value));
        }
    }
    probe.next_handle += 1;
    probe.next_handle
}

unsafe extern "C" fn probe_make_handle(user_data: *mut c_void) -> u64 {
    let probe = unsafe { probe(user_data) };
    probe.next_handle += 1;
    probe.next_handle
}

unsafe extern "C" fn probe_release(_user_data: *mut c_void, _handle: u64) {}

unsafe extern "C" fn probe_move_to(user_data: *mut c_void, _path: u64, x: f32, y: f32) {
    let probe = unsafe { probe(user_data) };
    probe.mix(f64::from(x));
    probe.mix(f64::from(y));
}

unsafe extern "C" fn probe_line_to(user_data: *mut c_void, _path: u64, x: f32, y: f32) {
    let probe = unsafe { probe(user_data) };
    probe.mix(f64::from(x));
    probe.mix(f64::from(y));
}

unsafe extern "C" fn probe_cubic_to(
    user_data: *mut c_void,
    _path: u64,
    ox: f32,
    oy: f32,
    ix: f32,
    iy: f32,
    x: f32,
    y: f32,
) {
    let probe = unsafe { probe(user_data) };
    for value in [ox, oy, ix, iy, x, y] {
        probe.mix(f64::from(value));
    }
}

unsafe extern "C" fn probe_paint_color(user_data: *mut c_void, _paint: u64, color: u32) {
    unsafe { probe(user_data) }.mix(f64::from(color));
}

unsafe extern "C" fn probe_transform(user_data: *mut c_void, transform: *const f32) {
    let probe = unsafe { probe(user_data) };
    let values = unsafe { std::slice::from_raw_parts(transform, 6) };
    for value in values {
        probe.mix(f64::from(*value));
    }
}

unsafe extern "C" fn probe_draw_path(user_data: *mut c_void, _path: u64, _paint: u64) {
    unsafe { probe(user_data) }.draw_paths += 1;
}

fn probe_callbacks(probe: &mut GeometryProbe) -> NuxRenderCallbacks {
    NuxRenderCallbacks {
        user_data: (probe as *mut GeometryProbe).cast::<c_void>(),
        make_render_path: Some(probe_make_render_path),
        make_empty_render_path: Some(probe_make_handle),
        make_render_paint: Some(probe_make_handle),
        release_render_path: Some(probe_release),
        release_render_paint: Some(probe_release),
        release_render_shader: Some(probe_release),
        render_path_move_to: Some(probe_move_to),
        render_path_line_to: Some(probe_line_to),
        render_path_cubic_to: Some(probe_cubic_to),
        render_paint_color: Some(probe_paint_color),
        transform: Some(probe_transform),
        draw_path: Some(probe_draw_path),
        ..NuxRenderCallbacks::default()
    }
}

/// Import a fixture, instantiate artboard 0, optionally set `num`, bind, advance
/// and draw, returning the geometry checksum captured through the render vtable.
fn draw_geometry_checksum(number: Option<f32>) -> f64 {
    let bytes = fixture_bytes(VM_FIXTURE);
    let mut probe = GeometryProbe::default();
    let callbacks = probe_callbacks(&mut probe);
    let mut file: *mut NuxFile = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_file_import(bytes.as_ptr(), bytes.len(), &callbacks, &mut file) },
        NuxStatus::Ok
    );

    let mut instance: *mut NuxArtboardInstance = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_artboard_instance_new(file, 0, &mut instance) },
        NuxStatus::Ok
    );

    let mut view_model: *mut NuxViewModelInstance = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_view_model_instance_new_default(instance, &mut view_model) },
        NuxStatus::Ok
    );
    assert!(!view_model.is_null());

    if let Some(value) = number {
        let name = CString::new("num").unwrap();
        assert_eq!(
            unsafe { nux_view_model_instance_set_number(view_model, name.as_ptr(), value) },
            NuxStatus::Ok
        );
    }

    assert_eq!(
        unsafe { nux_artboard_instance_bind_view_model(instance, view_model) },
        NuxStatus::Ok
    );
    assert_eq!(
        unsafe { nux_artboard_instance_advance(instance, 0.0, std::ptr::null_mut()) },
        NuxStatus::Ok
    );

    assert_eq!(
        unsafe { nux_artboard_instance_draw(instance) },
        NuxStatus::Ok
    );
    assert!(probe.draw_paths > 0, "expected the artboard to draw paths");

    unsafe {
        nux_view_model_instance_free(view_model);
        nux_artboard_instance_free(instance);
        nux_file_free(file);
    }
    probe.checksum
}

#[test]
fn c_api_view_model_absent_reports_not_found() {
    // smi_test.riv artboards carry the -1 "no view model" sentinel.
    let file = import_fixture(SMI_FIXTURE);
    let mut instance: *mut NuxArtboardInstance = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_artboard_instance_new(file, SMI_INPUT_ARTBOARD, &mut instance) },
        NuxStatus::Ok
    );
    let mut view_model: *mut NuxViewModelInstance = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_view_model_instance_new_default(instance, &mut view_model) },
        NuxStatus::NotFound
    );
    assert!(view_model.is_null());
    // Null out-pointer is rejected before anything else.
    assert_eq!(
        unsafe { nux_view_model_instance_new_default(instance, std::ptr::null_mut()) },
        NuxStatus::NullArgument
    );

    unsafe {
        nux_artboard_instance_free(instance);
        nux_file_free(file);
    }
}

fn minimal_glb_bytes() -> Vec<u8> {
    let mut bin = Vec::new();
    for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        bin.extend_from_slice(&f.to_le_bytes());
    }
    let json_str = format!(
        r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
        bin.len()
    );
    let mut json = json_str.into_bytes();
    while json.len() % 4 != 0 {
        json.push(b' ');
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total as u32).to_le_bytes());
    glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    glb.extend_from_slice(&json);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    glb.extend_from_slice(&bin);
    glb
}

fn minimal_animated_shader_rstb() -> Vec<u8> {
    let mut nxif = Vec::new();
    nxif.extend_from_slice(b"NXIF");
    nxif.push(1); // version
    nxif.push(0); // Surface
    nxif.push(0); // Quad
    nxif.push(1); // uses_time = true
    nxif.extend_from_slice(&0u32.to_le_bytes()); // ubo_size = 0
    nxif.push(0); // input_count = 0 (u8)
    nxif.push(0); // texture_count = 0 (u8)

    let mut out = vec![0u8];
    out.extend_from_slice(&0x5253_5442u32.to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.push(0); // variant_count
    out.push(1); // section_count
    out.push(129); // NUX_INTERFACE_SECTION
    out.extend_from_slice(&(nxif.len() as u16).to_le_bytes());
    out.extend_from_slice(&nxif);
    out
}

#[test]
fn c_api_register_model3d_artboard_advance_changed_and_cross_step_orbit() {
    use nux_capi::{
        NUX_FILE_ASSET_KIND_MODEL3D, NUX_PLAYER_POINTER_KIND_DOWN, NUX_PLAYER_POINTER_KIND_MOVE,
        NUX_PLAYER_POINTER_KIND_UP, NUX_SCENE_COMMAND_OBJECT_LOADED, NuxPlayer, NuxPlayerDriver,
        NuxPlayerDriverRound, NuxPlayerPointerEvent, NuxPlayerSchedulingInfo, NuxPlayerStep,
        NuxPlayerStepResult, NuxSceneCommandOutcome, NuxSceneObject, NuxSceneWriter,
        nux_file_new_empty, nux_file_register_model3d, nux_file_register_shader,
        nux_player_driver_set, nux_player_free, nux_player_new_default,
        nux_player_set_reduce_motion, nux_player_step, nux_player_step_result_free,
        nux_player_step_result_scheduling, nux_scene_writer_apply_commands,
    };

    let callbacks = NuxRenderCallbacks::default();
    let mut file: *mut NuxFile = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_file_new_empty(200.0, 200.0, &callbacks, &mut file) },
        NuxStatus::Ok
    );

    let name = "models/trophy.glb";
    let name_view = NuxStringView {
        data: name.as_ptr().cast(),
        len: name.len(),
    };
    let empty_name = NuxStringView {
        data: std::ptr::null(),
        len: 0,
    };
    let glb = minimal_glb_bytes();

    // Validation errors: empty name, empty bytes, invalid GLB bytes.
    assert_eq!(
        unsafe { nux_file_register_model3d(file, empty_name, glb.as_ptr(), glb.len()) },
        NuxStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { nux_file_register_model3d(file, name_view, b"not-a-glb".as_ptr(), 9) },
        NuxStatus::ImportError
    );

    // Valid GLB registers cleanly and shows up in file asset catalog with kind MODEL3D & ext "glb".
    assert_eq!(
        unsafe { nux_file_register_model3d(file, name_view, glb.as_ptr(), glb.len()) },
        NuxStatus::Ok
    );
    let mut asset_count = 0usize;
    assert_eq!(
        unsafe { nux_file_asset_count(file, &mut asset_count) },
        NuxStatus::Ok
    );
    assert_eq!(asset_count, 1);
    let mut desc = NuxFileAssetDescriptorView::default();
    assert_eq!(
        unsafe { nux_file_asset_descriptor(file, 0, &mut desc) },
        NuxStatus::Ok
    );
    assert_eq!(desc.kind, NUX_FILE_ASSET_KIND_MODEL3D);
    assert_eq!(string_view_to_owned(desc.name), name);
    assert_eq!(string_view_to_owned(desc.file_extension), "glb");

    // Register an animated shader as well.
    let shader_name = "shaders/clock.wgsl";
    let shader_view = NuxStringView {
        data: shader_name.as_ptr().cast(),
        len: shader_name.len(),
    };
    let rstb = minimal_animated_shader_rstb();
    assert_eq!(
        unsafe { nux_file_register_shader(file, shader_view, rstb.as_ptr(), rstb.len()) },
        NuxStatus::Ok
    );

    // Build a scene with an orbitable Model3d + an animated ShaderDrawable via player driver.
    let mut b = nux::engine::NxcbBuilder::new();
    b.create(1, 409, Some(nux::engine::ObjectRef::Loaded(0)), None)
        .create(2, 61000, Some(nux::engine::ObjectRef::Id(1)), None) // LayoutCssStyle
        .set_unsigned(nux::engine::ObjectRef::Id(2), 61000, 1) // DISPLAY = flex
        .set_unsigned(nux::engine::ObjectRef::Id(2), 61021, 1) // WIDTH_KIND = px
        .set_number(nux::engine::ObjectRef::Id(2), 61022, 200.0)
        .set_unsigned(nux::engine::ObjectRef::Id(2), 61024, 1) // HEIGHT_KIND = px
        .set_number(nux::engine::ObjectRef::Id(2), 61025, 200.0)
        .create(3, 63014, Some(nux::engine::ObjectRef::Id(1)), None) // Model3d
        .set_asset(nux::engine::ObjectRef::Id(3), 63060, name)
        .set_bool(nux::engine::ObjectRef::Id(3), 63065, true) // orbitEnabled
        .create(4, 63000, Some(nux::engine::ObjectRef::Id(1)), None) // ShaderDrawable
        .set_asset(nux::engine::ObjectRef::Id(4), 63000, shader_name);
    let nxcb = b.finish();

    struct OneShotDriver {
        bytes: Vec<u8>,
        applied: bool,
    }
    unsafe extern "C" fn drive_once(
        ctx: *mut std::ffi::c_void,
        _round: *const NuxPlayerDriverRound,
        writer: *mut NuxSceneWriter,
    ) -> NuxStatus {
        let state = unsafe { &mut *ctx.cast::<OneShotDriver>() };
        if state.applied {
            return NuxStatus::Ok;
        }
        state.applied = true;
        let target = NuxSceneObject {
            struct_size: u32::try_from(std::mem::size_of::<NuxSceneObject>()).unwrap(),
            local_id: 0,
            path: std::ptr::null(),
            path_len: 0,
            row_keys: std::ptr::null(),
            row_key_count: 0,
            object_kind: NUX_SCENE_COMMAND_OBJECT_LOADED,
            created_id: 0,
        };
        let mut outcome = NuxSceneCommandOutcome {
            struct_size: u32::try_from(std::mem::size_of::<NuxSceneCommandOutcome>()).unwrap(),
            refusal: u32::MAX,
            problem: 0,
            has_command_index: false,
            command_index: 0,
            has_byte_offset: false,
            byte_offset: 0,
            reason: NuxStringView::default(),
            revision: 0,
            rebuilt: false,
            created: std::ptr::null(),
            created_count: 0,
            dropped: std::ptr::null(),
            dropped_count: 0,
            moved: std::ptr::null(),
            moved_count: 0,
            played: std::ptr::null(),
            played_count: 0,
            ended: std::ptr::null(),
            ended_count: 0,
        };
        unsafe {
            nux_scene_writer_apply_commands(
                writer,
                &target,
                state.bytes.as_ptr(),
                state.bytes.len(),
                &mut outcome,
            )
        }
    }

    let mut inst: *mut NuxArtboardInstance = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_artboard_instance_new(file, 0, &mut inst) },
        NuxStatus::Ok
    );
    let mut player: *mut NuxPlayer = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_default(inst, &mut player) },
        NuxStatus::Ok
    );
    let mut driver_state = OneShotDriver {
        bytes: nxcb,
        applied: false,
    };
    let driver = NuxPlayerDriver {
        struct_size: u32::try_from(std::mem::size_of::<NuxPlayerDriver>()).unwrap(),
        context: std::ptr::from_mut(&mut driver_state).cast(),
        drive: Some(drive_once),
        release: None,
    };
    assert_eq!(
        unsafe { nux_player_driver_set(player, &driver) },
        NuxStatus::Ok
    );

    // Step 0 applies commands and wakes animated shader (`!settled`).
    let mut result: *mut NuxPlayerStepResult = std::ptr::null_mut();
    let step0 = NuxPlayerStep {
        elapsed_seconds: 0.016,
        ..NuxPlayerStep::default()
    };
    assert_eq!(
        unsafe { nux_player_step(player, &step0, &mut result) },
        NuxStatus::Ok
    );
    let mut sched = NuxPlayerSchedulingInfo::default();
    assert_eq!(
        unsafe { nux_player_step_result_scheduling(result, &mut sched) },
        NuxStatus::Ok
    );
    assert!(!sched.settled);
    assert_eq!(
        unsafe { nux_player_step_result_free(result) },
        NuxStatus::Ok
    );

    // Verify `nux_artboard_instance_advance` reports `out_changed == true` when the animated shader ticks.
    let mut changed = false;
    assert_eq!(
        unsafe { nux_artboard_instance_advance(inst, 0.016, &mut changed) },
        NuxStatus::Ok
    );
    assert!(
        changed,
        "nux_artboard_instance_advance must report out_changed=true when shaders advance"
    );

    // Enable reduced motion: shader stops owing time (`settled == true`) and `out_changed == false`.
    assert_eq!(
        unsafe { nux_player_set_reduce_motion(player, 1) },
        NuxStatus::Ok
    );
    let mut result_rm: *mut NuxPlayerStepResult = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_step(player, &step0, &mut result_rm) },
        NuxStatus::Ok
    );
    assert_eq!(
        unsafe { nux_player_step_result_scheduling(result_rm, &mut sched) },
        NuxStatus::Ok
    );
    assert!(
        sched.settled,
        "reduced_motion must silence uses_time-only shader scheduling"
    );
    assert_eq!(
        unsafe { nux_player_step_result_free(result_rm) },
        NuxStatus::Ok
    );
    let mut changed_rm = true;
    assert_eq!(
        unsafe { nux_artboard_instance_advance(inst, 0.016, &mut changed_rm) },
        NuxStatus::Ok
    );
    assert!(
        !changed_rm,
        "reduced_motion must freeze uses_time-only shader so out_changed is false"
    );

    // Cross-step orbit drag across separate nux_player_step calls:
    // Down (step 1) -> Move (step 2) -> Up (step 3) -> coasting `!settled`!
    let ev_down = NuxPlayerPointerEvent {
        kind: NUX_PLAYER_POINTER_KIND_DOWN,
        x: 100.0,
        y: 100.0,
        pointer_id: 1,
        timestamp_seconds: 1.0,
    };
    let step_down = NuxPlayerStep {
        elapsed_seconds: 0.016,
        pointers: &ev_down,
        pointer_count: 1,
        ..NuxPlayerStep::default()
    };
    let mut res_down = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_step(player, &step_down, &mut res_down) },
        NuxStatus::Ok
    );
    assert_eq!(
        unsafe { nux_player_step_result_free(res_down) },
        NuxStatus::Ok
    );

    let ev_move = NuxPlayerPointerEvent {
        kind: NUX_PLAYER_POINTER_KIND_MOVE,
        x: 160.0,
        y: 100.0,
        pointer_id: 1,
        timestamp_seconds: 1.016,
    };
    let step_move = NuxPlayerStep {
        elapsed_seconds: 0.016,
        pointers: &ev_move,
        pointer_count: 1,
        ..NuxPlayerStep::default()
    };
    let mut res_move = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_step(player, &step_move, &mut res_move) },
        NuxStatus::Ok
    );
    assert_eq!(
        unsafe { nux_player_step_result_free(res_move) },
        NuxStatus::Ok
    );

    let ev_up = NuxPlayerPointerEvent {
        kind: NUX_PLAYER_POINTER_KIND_UP,
        x: 160.0,
        y: 100.0,
        pointer_id: 1,
        timestamp_seconds: 1.032,
    };
    let step_up = NuxPlayerStep {
        elapsed_seconds: 0.016,
        pointers: &ev_up,
        pointer_count: 1,
        ..NuxPlayerStep::default()
    };
    let mut res_up = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_step(player, &step_up, &mut res_up) },
        NuxStatus::Ok
    );
    assert_eq!(
        unsafe { nux_player_step_result_scheduling(res_up, &mut sched) },
        NuxStatus::Ok
    );
    assert!(
        !sched.settled,
        "cross-step orbit drag must preserve angular velocity and coast on release"
    );
    assert_eq!(
        unsafe { nux_player_step_result_free(res_up) },
        NuxStatus::Ok
    );

    // And `nux_artboard_instance_advance` reports `out_changed == true` while model3d coasts!
    let mut changed_orbit = false;
    assert_eq!(
        unsafe { nux_artboard_instance_advance(inst, 0.016, &mut changed_orbit) },
        NuxStatus::Ok
    );
    assert!(
        changed_orbit,
        "nux_artboard_instance_advance must report out_changed=true while model3d coasts"
    );

    // Aging on `Up` timestamp: Down(t=2.0) -> Move(t=2.016) -> Up(t=2.500) with no
    // intermediate idle step (release_idle_dt = 0.484s > 0.15s) must discard fling velocity!
    let ev_down2 = NuxPlayerPointerEvent {
        kind: NUX_PLAYER_POINTER_KIND_DOWN,
        x: 100.0,
        y: 100.0,
        pointer_id: 2,
        timestamp_seconds: 2.0,
    };
    let ev_move2 = NuxPlayerPointerEvent {
        kind: NUX_PLAYER_POINTER_KIND_MOVE,
        x: 160.0,
        y: 100.0,
        pointer_id: 2,
        timestamp_seconds: 2.016,
    };
    let ev_up2 = NuxPlayerPointerEvent {
        kind: NUX_PLAYER_POINTER_KIND_UP,
        x: 160.0,
        y: 100.0,
        pointer_id: 2,
        timestamp_seconds: 2.500,
    };
    for ev in [ev_down2, ev_move2, ev_up2] {
        let step_ev = NuxPlayerStep {
            elapsed_seconds: 0.0,
            pointers: &ev,
            pointer_count: 1,
            ..NuxPlayerStep::default()
        };
        let mut res_ev = std::ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_step(player, &step_ev, &mut res_ev) },
            NuxStatus::Ok
        );
        if ev.kind == NUX_PLAYER_POINTER_KIND_UP {
            assert_eq!(
                unsafe { nux_player_step_result_scheduling(res_ev, &mut sched) },
                NuxStatus::Ok
            );
            assert!(
                sched.settled,
                "stale Up timestamp (>150ms after last Move) must discard fling velocity"
            );
        }
        assert_eq!(
            unsafe { nux_player_step_result_free(res_ev) },
            NuxStatus::Ok
        );
    }

    unsafe {
        nux_player_free(player);
        nux_artboard_instance_free(inst);
        nux_file_free(file);
    }
}

#[test]
fn capi_forwards_scene3d_script_events_and_audio_commands_through_driver_and_step_result() {
    use nux_capi::{
        NUX_HOST_VALUE_KIND_NUMBER, NUX_HOST_VALUE_KIND_OBJECT, NUX_HOST_VALUE_KIND_STRING,
        NUX_PLAYER_EVENT_PROPERTY_KIND_NUMBER, NUX_SCENE_COMMAND_OBJECT_LOADED,
        NuxArtboardInstance, NuxFile, NuxHostCommandView, NuxHostValueChildView, NuxHostValueView,
        NuxPlayer, NuxPlayerDriver, NuxPlayerDriverReport, NuxPlayerDriverRound,
        NuxPlayerEventPropertyView, NuxPlayerEventView, NuxPlayerStep, NuxPlayerStepInfo,
        NuxPlayerStepResult, NuxSceneCommandOutcome, NuxSceneObject, NuxSceneWriter, NuxStatus,
        NuxStringView, nux_artboard_instance_free, nux_artboard_instance_new, nux_file_free,
        nux_file_new_empty, nux_file_register_script, nux_player_driver_set, nux_player_free,
        nux_player_new_default, nux_player_step, nux_player_step_result_event,
        nux_player_step_result_event_property, nux_player_step_result_event_view_model_instance,
        nux_player_step_result_free, nux_player_step_result_host_command,
        nux_player_step_result_host_value, nux_player_step_result_host_value_child,
        nux_player_step_result_info, nux_scene_writer_apply_commands,
    };

    fn compile_luau_bytes(source: &str) -> Vec<u8> {
        use nux_luau_compiler::functions::luau_compile::luau_compile;
        nux_luau_common::set_all_flags(true);
        let mut output_size = 0usize;
        let output = luau_compile(
            source.as_ptr().cast(),
            source.len(),
            std::ptr::null_mut(),
            &mut output_size,
        );
        assert!(!output.is_null(), "compile test luau");
        let bytes = unsafe { std::slice::from_raw_parts(output.cast::<u8>(), output_size) };
        let mut enveloped = Vec::with_capacity(1 + bytes.len());
        enveloped.push(0u8);
        enveloped.extend_from_slice(bytes);
        enveloped
    }

    let luau = r#"
        local Q = Quat.fromAxisAngle(vector.create(0, 1, 0), 0.5)
        return function(scene)
            local _ = Q
            local sfx = scene:audio("sfx/hit.wav")
            return {
                update = function(self)
                    sfx:play({ volume = 0.75 })
                    scene:emit("scored", 42)
                end,
            }
        end
    "#;
    let bytecode = compile_luau_bytes(luau);

    let callbacks = NuxRenderCallbacks::default();
    let mut file: *mut NuxFile = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_file_new_empty(400.0, 400.0, &callbacks, &mut file) },
        NuxStatus::Ok
    );
    let script_name = "scene.luau";
    assert_eq!(
        unsafe {
            nux_file_register_script(
                file,
                NuxStringView {
                    data: script_name.as_ptr().cast(),
                    len: script_name.len(),
                },
                bytecode.as_ptr(),
                bytecode.len(),
            )
        },
        NuxStatus::Ok
    );

    let mut b = nux::engine::NxcbBuilder::new();
    b.create(1, 409, Some(nux::engine::ObjectRef::Loaded(0)), None);
    b.create(
        3,
        nux::engine::scene3d::TYPE_SCENE3D,
        Some(nux::engine::ObjectRef::Id(1)),
        None,
    );
    b.set_asset(
        nux::engine::ObjectRef::Id(3),
        nux::engine::scene3d::PROP_SCENE3D_SCRIPT_ASSET_ID,
        script_name,
    );
    let nxcb = b.finish();

    struct DriverState {
        nxcb: Vec<u8>,
        applied: bool,
        driver_events: Vec<(u32, String, bool, u64, Option<f32>)>,
    }

    unsafe extern "C" fn drive_fn(
        ctx: *mut std::ffi::c_void,
        round: *const NuxPlayerDriverRound,
        writer: *mut NuxSceneWriter,
    ) -> NuxStatus {
        let state = unsafe { &mut *ctx.cast::<DriverState>() };
        let round = unsafe { &*round };
        for i in 0..round.report_count {
            let report = unsafe {
                &*round
                    .reports
                    .cast::<u8>()
                    .add(i * round.report_stride)
                    .cast::<NuxPlayerDriverReport>()
            };
            let name = if report.name.data.is_null() {
                String::new()
            } else {
                let bytes =
                    unsafe { std::slice::from_raw_parts(report.name.data.cast(), report.name.len) };
                String::from_utf8_lossy(bytes).into_owned()
            };
            let num_payload = if report.property_count > 0 && !report.properties.is_null() {
                let prop = unsafe { &*report.properties };
                (prop.kind == NUX_PLAYER_EVENT_PROPERTY_KIND_NUMBER).then_some(prop.number_value)
            } else {
                None
            };
            state.driver_events.push((
                report.event_core_type,
                name,
                report.has_created_target,
                report.created_target_id,
                num_payload,
            ));
        }
        if !state.applied {
            state.applied = true;
            let target = NuxSceneObject {
                struct_size: u32::try_from(std::mem::size_of::<NuxSceneObject>()).unwrap(),
                local_id: 0,
                path: std::ptr::null(),
                path_len: 0,
                row_keys: std::ptr::null(),
                row_key_count: 0,
                created_id: 0,
                object_kind: NUX_SCENE_COMMAND_OBJECT_LOADED,
            };
            let mut outcome = NuxSceneCommandOutcome {
                struct_size: u32::try_from(std::mem::size_of::<NuxSceneCommandOutcome>()).unwrap(),
                refusal: 0,
                problem: 0,
                has_command_index: false,
                command_index: 0,
                has_byte_offset: false,
                byte_offset: 0,
                reason: NuxStringView::default(),
                revision: 0,
                rebuilt: false,
                created: std::ptr::null(),
                created_count: 0,
                dropped: std::ptr::null(),
                dropped_count: 0,
                moved: std::ptr::null(),
                moved_count: 0,
                played: std::ptr::null(),
                played_count: 0,
                ended: std::ptr::null(),
                ended_count: 0,
            };
            return unsafe {
                nux_scene_writer_apply_commands(
                    writer,
                    &target,
                    state.nxcb.as_ptr(),
                    state.nxcb.len(),
                    &mut outcome,
                )
            };
        }
        NuxStatus::Ok
    }

    let mut inst: *mut NuxArtboardInstance = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_artboard_instance_new(file, 0, &mut inst) },
        NuxStatus::Ok
    );
    let mut player: *mut NuxPlayer = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_default(inst, &mut player) },
        NuxStatus::Ok
    );
    let mut state = DriverState {
        nxcb,
        applied: false,
        driver_events: Vec::new(),
    };
    let driver = NuxPlayerDriver {
        struct_size: u32::try_from(std::mem::size_of::<NuxPlayerDriver>()).unwrap(),
        context: std::ptr::from_mut(&mut state).cast(),
        drive: Some(drive_fn),
        release: None,
    };
    assert_eq!(
        unsafe { nux_player_driver_set(player, &driver) },
        NuxStatus::Ok
    );

    let step = NuxPlayerStep {
        elapsed_seconds: 0.016,
        ..NuxPlayerStep::default()
    };
    let mut result: *mut NuxPlayerStepResult = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_step(player, &step, &mut result) },
        NuxStatus::Ok
    );

    // 1. Driver must have received the typed ScriptEvent with created target id 3!
    assert_eq!(
        state.driver_events,
        vec![(63101, "scored".to_owned(), true, 3, Some(42.0))],
        "EngineCDriver must forward ScriptEvent with created target id and typed payload"
    );

    // 2. Step result must expose both the ScriptEvent and the audio host command!
    let mut info = NuxPlayerStepInfo::default();
    assert_eq!(
        unsafe { nux_player_step_result_info(result, &mut info) },
        NuxStatus::Ok
    );
    assert_eq!(info.event_count, 1);
    assert_eq!(info.host_command_count, 1);

    let mut ev_view = NuxPlayerEventView::default();
    assert_eq!(
        unsafe { nux_player_step_result_event(result, 0, &mut ev_view) },
        NuxStatus::Ok
    );
    assert_eq!(ev_view.event_local_index, 0);
    assert_eq!(ev_view.target.len, 0);
    assert_eq!(ev_view.event_core_type, 63101);
    assert_eq!(ev_view.property_count, 1);
    assert!(ev_view.has_created_target);
    assert_eq!(ev_view.created_target_id, 3);
    let mut src_id = 0u64;
    assert_eq!(
        unsafe { nux_player_step_result_event_view_model_instance(result, 0, &mut src_id) },
        NuxStatus::NotFound,
        "Scene3D command object ID must not be confused with a view-model instance"
    );
    let mut prop_view = NuxPlayerEventPropertyView::default();
    assert_eq!(
        unsafe { nux_player_step_result_event_property(result, 0, 0, &mut prop_view) },
        NuxStatus::Ok
    );
    assert_eq!(prop_view.kind, NUX_PLAYER_EVENT_PROPERTY_KIND_NUMBER);
    assert!((prop_view.number_value - 42.0).abs() < 1e-4);

    let mut cmd_view = NuxHostCommandView::default();
    assert_eq!(
        unsafe { nux_player_step_result_host_command(result, 0, &mut cmd_view) },
        NuxStatus::Ok
    );
    let cmd_name = unsafe {
        std::str::from_utf8(std::slice::from_raw_parts(
            cmd_view.name.data.cast(),
            cmd_view.name.len,
        ))
        .unwrap()
    };
    assert_eq!(cmd_name, "scene3d.audio");
    let mut root_val = NuxHostValueView::default();
    assert_eq!(
        unsafe {
            nux_player_step_result_host_value(result, cmd_view.root_value_index, &mut root_val)
        },
        NuxStatus::Ok
    );
    assert_eq!(root_val.kind, NUX_HOST_VALUE_KIND_OBJECT);
    assert_eq!(root_val.child_count, 6);
    let mut path_child = NuxHostValueChildView::default();
    assert_eq!(
        unsafe {
            nux_player_step_result_host_value_child(
                result,
                cmd_view.root_value_index,
                1,
                &mut path_child,
            )
        },
        NuxStatus::Ok
    );
    let mut path_val = NuxHostValueView::default();
    assert_eq!(
        unsafe { nux_player_step_result_host_value(result, path_child.value_index, &mut path_val) },
        NuxStatus::Ok
    );
    assert_eq!(path_val.kind, NUX_HOST_VALUE_KIND_STRING);
    let path_str = unsafe {
        std::str::from_utf8(std::slice::from_raw_parts(
            path_val.string_value.data.cast(),
            path_val.string_value.len,
        ))
        .unwrap()
    };
    assert_eq!(path_str, "sfx/hit.wav");
    let mut owner_child = NuxHostValueChildView::default();
    assert_eq!(
        unsafe {
            nux_player_step_result_host_value_child(
                result,
                cmd_view.root_value_index,
                5,
                &mut owner_child,
            )
        },
        NuxStatus::Ok
    );
    let owner_key = unsafe {
        std::str::from_utf8(std::slice::from_raw_parts(
            owner_child.key.data.cast(),
            owner_child.key.len,
        ))
        .unwrap()
    };
    assert_eq!(owner_key, "ownerId");
    let mut owner_val = NuxHostValueView::default();
    assert_eq!(
        unsafe {
            nux_player_step_result_host_value(result, owner_child.value_index, &mut owner_val)
        },
        NuxStatus::Ok
    );
    assert_eq!(owner_val.kind, NUX_HOST_VALUE_KIND_NUMBER);
    assert!(owner_val.number_value >= 1.0);

    unsafe {
        nux_player_step_result_free(result);
        nux_player_free(player);
        nux_artboard_instance_free(inst);
        nux_file_free(file);
    }
}

#[test]
fn c_api_register_shader_accepts_per_platform_sliced_rstb_envelopes() {
    use nux::render_api::shader_asset::{
        APPLE_METAL_BINDING_MAP_TARGET, APPLE_METAL_SOURCE_TARGET, ENTRY_BINDINGS_SECTION,
        NUX_INTERFACE_SECTION, RSTB_MAGIC, RSTB_VERSION, RstbTargetProfile,
        SUPPLEMENTAL_REFLECTION_SECTION, VULKAN_SPIRV_BINDING_MAP_TARGET,
        VULKAN_SPIRV_SOURCE_TARGET, WEBGL2_BINDING_MAP_TARGET, WEBGL2_FRAGMENT_FIXUP_TARGET,
        WEBGL2_SOURCE_TARGET, WEBGL2_VERTEX_FIXUP_TARGET, WGSL_BINDING_MAP_TARGET,
        WGSL_SOURCE_TARGET, slice_enveloped_rstb,
    };
    use nux_capi::{nux_file_new_empty, nux_file_register_shader};
    use sha2::Digest as _;

    let mut nxif = Vec::new();
    nxif.extend_from_slice(b"NXIF");
    nxif.push(1); // version
    nxif.push(0); // hook_kind = Surface
    nxif.push(0); // geometry = Quad
    nxif.push(1); // uses_time = true
    nxif.extend_from_slice(&0u32.to_le_bytes()); // ubo_size = 0
    nxif.push(0); // input_count = 0
    nxif.push(0); // texture_count = 0

    let whole_module = |src: &[u8]| -> Vec<u8> {
        let mut b = vec![1u8, 1u8]; // 1 fragment entry
        b.extend_from_slice(&(7u16).to_le_bytes());
        b.extend_from_slice(b"fs_main");
        b.extend_from_slice(&(7u16).to_le_bytes());
        b.extend_from_slice(b"fs_main");
        b.extend_from_slice(&(src.len() as u32).to_le_bytes());
        b.extend_from_slice(src);
        b
    };
    let per_entry = |src: &[u8]| -> Vec<u8> {
        let mut b = vec![1u8, 1u8]; // 1 fragment entry
        b.extend_from_slice(&(7u16).to_le_bytes());
        b.extend_from_slice(b"fs_main");
        b.extend_from_slice(&(4u16).to_le_bytes());
        b.extend_from_slice(b"main");
        b.extend_from_slice(&(src.len() as u32).to_le_bytes());
        b.extend_from_slice(src);
        b
    };
    let wgsl_blob = whole_module(b"wgsl");
    let glsl_blob = per_entry(b"#version 300 es\nvoid main(){}");
    let msl_blob = whole_module(b"msl");
    let spv_blob = whole_module(&[0x03, 0x02, 0x23, 0x07]);
    let bmap: Vec<u8> = vec![3, 2, 18, 0, 0, 0, 0, 0, 9, 0, 0, 0];
    let mut refl = vec![1u8];
    refl.extend_from_slice(&sha2::Sha256::digest(&msl_blob));
    refl.extend_from_slice(&sha2::Sha256::digest(&bmap));
    refl.push(1);
    refl.push(1);
    refl.extend_from_slice(&(7u16).to_le_bytes());
    refl.extend_from_slice(b"fs_main");
    refl.extend_from_slice(&(7u16).to_le_bytes());
    refl.extend_from_slice(b"fs_main");
    for wg in [1u32, 1, 1] {
        refl.extend_from_slice(&wg.to_le_bytes());
    }
    refl.extend_from_slice(&[0, 0]);
    refl.extend_from_slice(&0u16.to_le_bytes());

    let mut entry_bindings = vec![1u8, 1u8];
    entry_bindings.extend_from_slice(&(7u16).to_le_bytes());
    entry_bindings.extend_from_slice(b"fs_main");
    entry_bindings.push(0);

    let variants: &[(u8, &[u8])] = &[
        (WGSL_SOURCE_TARGET, &wgsl_blob),
        (WGSL_BINDING_MAP_TARGET, &bmap),
        (WEBGL2_SOURCE_TARGET, &glsl_blob),
        (WEBGL2_BINDING_MAP_TARGET, &bmap),
        (WEBGL2_VERTEX_FIXUP_TARGET, b"\x01\x00\x00"),
        (WEBGL2_FRAGMENT_FIXUP_TARGET, b"\x01\x00\x00"),
        (APPLE_METAL_SOURCE_TARGET, &msl_blob),
        (APPLE_METAL_BINDING_MAP_TARGET, &bmap),
        (VULKAN_SPIRV_SOURCE_TARGET, &spv_blob),
        (VULKAN_SPIRV_BINDING_MAP_TARGET, &bmap),
    ];
    let sections: &[(u8, &[u8])] = &[
        (ENTRY_BINDINGS_SECTION, &entry_bindings),
        (SUPPLEMENTAL_REFLECTION_SECTION, &refl),
        (NUX_INTERFACE_SECTION, &nxif),
    ];

    let mut full = vec![0u8];
    full.extend_from_slice(&RSTB_MAGIC.to_le_bytes());
    full.extend_from_slice(&RSTB_VERSION.to_le_bytes());
    full.push(variants.len() as u8);
    full.push(sections.len() as u8);
    let mut offset = 0u32;
    for &(target, blob) in variants {
        full.push(target);
        full.extend_from_slice(&offset.to_le_bytes());
        full.extend_from_slice(&(blob.len() as u32).to_le_bytes());
        offset += blob.len() as u32;
    }
    for &(tag, payload) in sections {
        full.push(tag);
        full.extend_from_slice(&(payload.len() as u16).to_le_bytes());
        full.extend_from_slice(payload);
    }
    for &(_, blob) in variants {
        full.extend_from_slice(blob);
    }

    let callbacks = NuxRenderCallbacks::default();
    let mut file: *mut NuxFile = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_file_new_empty(200.0, 200.0, &callbacks, &mut file) },
        NuxStatus::Ok
    );

    for (name, profile) in [
        ("shaders/apple.wgsl", RstbTargetProfile::AppleMetal),
        ("shaders/android.wgsl", RstbTargetProfile::AndroidVulkan),
        ("shaders/web.wgsl", RstbTargetProfile::Web),
    ] {
        let sliced = slice_enveloped_rstb(&full, profile).unwrap();
        let name_view = NuxStringView {
            data: name.as_ptr().cast(),
            len: name.len(),
        };
        assert_eq!(
            unsafe { nux_file_register_shader(file, name_view, sliced.as_ptr(), sliced.len()) },
            NuxStatus::Ok,
            "nux_file_register_shader failed for {profile}"
        );
    }

    // Truncated envelope still fails closed through the C API.
    let bad_name = "shaders/bad.wgsl";
    let bad_view = NuxStringView {
        data: bad_name.as_ptr().cast(),
        len: bad_name.len(),
    };
    let bad_bytes = &full[..8];
    assert_eq!(
        unsafe { nux_file_register_shader(file, bad_view, bad_bytes.as_ptr(), bad_bytes.len()) },
        NuxStatus::ImportError
    );

    unsafe { nux_file_free(file) };
}

#[test]
fn player_step_marshals_nux_haptic_host_commands_for_pulses_and_stop() {
    use nux::engine::{
        NxcbBuilder, ObjectRef, PROP_KEYFRAME_HAPTIC_DURATION_MS, PROP_KEYFRAME_HAPTIC_INTENSITY,
        TYPE_KEYFRAME_HAPTIC,
        motion::{
            PROP_ANIM_DURATION, PROP_ANIM_FPS, PROP_ANIM_LOOP, PROP_KEYED_OBJECT_ID,
            PROP_KEYED_PROPERTY_KEY, PROP_KEYFRAME_FRAME, TYPE_KEYED_OBJECT, TYPE_KEYED_PROPERTY,
            TYPE_LINEAR_ANIMATION,
        },
        scene::TYPE_LAYOUT_COMPONENT,
    };
    use nux_capi::*;

    const ROOT: ObjectRef = ObjectRef::Loaded(0);
    let mut setup_b = NxcbBuilder::new();
    setup_b
        .create(1, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
        .create(10, TYPE_LINEAR_ANIMATION, None, None)
        .set_unsigned(ObjectRef::Id(10), PROP_ANIM_FPS, 1000)
        .set_unsigned(ObjectRef::Id(10), PROP_ANIM_DURATION, 100)
        .set_unsigned(ObjectRef::Id(10), PROP_ANIM_LOOP, 0)
        .create(11, TYPE_KEYED_OBJECT, Some(ObjectRef::Id(10)), None)
        .set_unsigned(ObjectRef::Id(11), PROP_KEYED_OBJECT_ID, 0)
        .create(12, TYPE_KEYED_PROPERTY, Some(ObjectRef::Id(11)), None)
        .set_unsigned(ObjectRef::Id(12), PROP_KEYED_PROPERTY_KEY, 0)
        .create(13, TYPE_KEYFRAME_HAPTIC, Some(ObjectRef::Id(12)), None)
        .set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_FRAME, 5)
        .set_unsigned(ObjectRef::Id(13), PROP_KEYFRAME_HAPTIC_DURATION_MS, 3)
        .set_number(ObjectRef::Id(13), PROP_KEYFRAME_HAPTIC_INTENSITY, 0.8)
        .create(14, TYPE_KEYFRAME_HAPTIC, Some(ObjectRef::Id(12)), None)
        .set_unsigned(ObjectRef::Id(14), PROP_KEYFRAME_FRAME, 12)
        .set_unsigned(ObjectRef::Id(14), PROP_KEYFRAME_HAPTIC_DURATION_MS, 500)
        .set_number(ObjectRef::Id(14), PROP_KEYFRAME_HAPTIC_INTENSITY, 0.6)
        .play(100, ObjectRef::Id(10), &[Some(ObjectRef::Id(1))]);
    let setup_nxcb = setup_b.finish();

    let mut stop_b = NxcbBuilder::new();
    stop_b.end_motion(100);
    let stop_nxcb = stop_b.finish();

    struct DriverState {
        batches: Vec<Vec<u8>>,
        index: usize,
    }

    unsafe extern "C" fn drive_fn(
        ctx: *mut std::ffi::c_void,
        _round: *const NuxPlayerDriverRound,
        writer: *mut NuxSceneWriter,
    ) -> NuxStatus {
        let state = unsafe { &mut *ctx.cast::<DriverState>() };
        if state.index >= state.batches.len() {
            return NuxStatus::Ok;
        }
        let nxcb = &state.batches[state.index];
        state.index += 1;
        let target = NuxSceneObject {
            struct_size: u32::try_from(std::mem::size_of::<NuxSceneObject>()).unwrap(),
            local_id: 0,
            path: std::ptr::null(),
            path_len: 0,
            row_keys: std::ptr::null(),
            row_key_count: 0,
            created_id: 0,
            object_kind: NUX_SCENE_COMMAND_OBJECT_LOADED,
        };
        let mut outcome = NuxSceneCommandOutcome {
            struct_size: u32::try_from(std::mem::size_of::<NuxSceneCommandOutcome>()).unwrap(),
            refusal: 0,
            problem: 0,
            has_command_index: false,
            command_index: 0,
            has_byte_offset: false,
            byte_offset: 0,
            reason: NuxStringView::default(),
            revision: 0,
            rebuilt: false,
            created: std::ptr::null(),
            created_count: 0,
            dropped: std::ptr::null(),
            dropped_count: 0,
            moved: std::ptr::null(),
            moved_count: 0,
            played: std::ptr::null(),
            played_count: 0,
            ended: std::ptr::null(),
            ended_count: 0,
        };
        unsafe {
            nux_scene_writer_apply_commands(
                writer,
                &target,
                nxcb.as_ptr(),
                nxcb.len(),
                &mut outcome,
            )
        }
    }

    let callbacks = NuxRenderCallbacks::default();
    let mut file: *mut NuxFile = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_file_new_empty(200.0, 200.0, &callbacks, &mut file) },
        NuxStatus::Ok
    );
    let mut inst: *mut NuxArtboardInstance = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_artboard_instance_new(file, 0, &mut inst) },
        NuxStatus::Ok
    );
    let mut player: *mut NuxPlayer = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_default(inst, &mut player) },
        NuxStatus::Ok
    );
    let mut state = DriverState {
        batches: vec![setup_nxcb],
        index: 0,
    };
    let driver = NuxPlayerDriver {
        struct_size: u32::try_from(std::mem::size_of::<NuxPlayerDriver>()).unwrap(),
        context: std::ptr::from_mut(&mut state).cast(),
        drive: Some(drive_fn),
        release: None,
    };
    assert_eq!(
        unsafe { nux_player_driver_set(player, &driver) },
        NuxStatus::Ok
    );

    // Step 1: driver installs setup_nxcb (no pulses at t=0).
    let mut res1: *mut NuxPlayerStepResult = std::ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_player_step(
                player,
                &NuxPlayerStep {
                    elapsed_seconds: 0.0,
                    ..NuxPlayerStep::default()
                },
                &mut res1,
            )
        },
        NuxStatus::Ok
    );
    unsafe { nux_player_step_result_free(res1) };

    // Step 2: advance 16ms -> crosses both 5ms and 12ms pulses coalesced into one "nux.haptic" command!
    let mut res2: *mut NuxPlayerStepResult = std::ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_player_step(
                player,
                &NuxPlayerStep {
                    elapsed_seconds: 0.016,
                    ..NuxPlayerStep::default()
                },
                &mut res2,
            )
        },
        NuxStatus::Ok
    );
    let mut info = NuxPlayerStepInfo::default();
    assert_eq!(
        unsafe { nux_player_step_result_info(res2, &mut info) },
        NuxStatus::Ok
    );
    assert_eq!(info.host_command_count, 1);

    let mut cmd_view = NuxHostCommandView::default();
    assert_eq!(
        unsafe { nux_player_step_result_host_command(res2, 0, &mut cmd_view) },
        NuxStatus::Ok
    );
    let cmd_name = unsafe {
        std::str::from_utf8(std::slice::from_raw_parts(
            cmd_view.name.data.cast(),
            cmd_view.name.len,
        ))
        .unwrap()
    };
    assert_eq!(cmd_name, "nux.haptic");

    let mut root_val = NuxHostValueView::default();
    assert_eq!(
        unsafe {
            nux_player_step_result_host_value(res2, cmd_view.root_value_index, &mut root_val)
        },
        NuxStatus::Ok
    );
    assert_eq!(root_val.kind, NUX_HOST_VALUE_KIND_OBJECT);
    assert_eq!(root_val.child_count, 4); // action, offsetMs, ownerId, pulses

    let read_child = |res: *const NuxPlayerStepResult, parent_idx: usize, child_i: usize| {
        let mut child = NuxHostValueChildView::default();
        assert_eq!(
            unsafe {
                nux_player_step_result_host_value_child(res, parent_idx, child_i, &mut child)
            },
            NuxStatus::Ok
        );
        let key = if child.key.data.is_null() {
            String::new()
        } else {
            unsafe {
                std::str::from_utf8(std::slice::from_raw_parts(
                    child.key.data.cast(),
                    child.key.len,
                ))
                .unwrap()
                .to_owned()
            }
        };
        let mut val = NuxHostValueView::default();
        assert_eq!(
            unsafe { nux_player_step_result_host_value(res, child.value_index, &mut val) },
            NuxStatus::Ok
        );
        (key, child.value_index, val)
    };

    let (k_action, _, v_action) = read_child(res2, cmd_view.root_value_index, 0);
    assert_eq!(k_action, "action");
    let action_str = unsafe {
        std::str::from_utf8(std::slice::from_raw_parts(
            v_action.string_value.data.cast(),
            v_action.string_value.len,
        ))
        .unwrap()
    };
    assert_eq!(action_str, "pulses");

    let (k_offset, _, v_offset) = read_child(res2, cmd_view.root_value_index, 1);
    assert_eq!(k_offset, "offsetMs");
    assert!((v_offset.number_value - 5.0).abs() < 1e-3);

    let (k_owner, _, v_owner) = read_child(res2, cmd_view.root_value_index, 2);
    assert_eq!(k_owner, "ownerId");
    let owner_id = v_owner.number_value;
    assert!(owner_id >= 1.0);

    let (k_pulses, pulses_idx, v_pulses) = read_child(res2, cmd_view.root_value_index, 3);
    assert_eq!(k_pulses, "pulses");
    assert_eq!(v_pulses.kind, NUX_HOST_VALUE_KIND_LIST);
    assert_eq!(v_pulses.child_count, 2);

    let (_, p1_idx, v_p1) = read_child(res2, pulses_idx, 1);
    assert_eq!(v_p1.kind, NUX_HOST_VALUE_KIND_OBJECT);
    let (k_delay, _, v_delay) = read_child(res2, p1_idx, 0);
    assert_eq!(k_delay, "delayMs");
    assert!((v_delay.number_value - 4.0).abs() < 1e-3);
    let (k_eval, _, v_eval) = read_child(res2, p1_idx, 3);
    assert_eq!(k_eval, "evalOffsetMs");
    assert!((v_eval.number_value - 12.0).abs() < 1e-3);
    unsafe { nux_player_step_result_free(res2) };

    // Step 3: driver ends motion 100 -> emits "nux.haptic" action="stop" with matching ownerId!
    state.batches.push(stop_nxcb);
    let mut res3: *mut NuxPlayerStepResult = std::ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_player_step(
                player,
                &NuxPlayerStep {
                    elapsed_seconds: 0.016,
                    ..NuxPlayerStep::default()
                },
                &mut res3,
            )
        },
        NuxStatus::Ok
    );
    let mut info3 = NuxPlayerStepInfo::default();
    assert_eq!(
        unsafe { nux_player_step_result_info(res3, &mut info3) },
        NuxStatus::Ok
    );
    assert_eq!(info3.host_command_count, 1);
    let mut cmd3 = NuxHostCommandView::default();
    assert_eq!(
        unsafe { nux_player_step_result_host_command(res3, 0, &mut cmd3) },
        NuxStatus::Ok
    );
    let (k_a3, _, v_a3) = read_child(res3, cmd3.root_value_index, 0);
    assert_eq!(k_a3, "action");
    let a3_str = unsafe {
        std::str::from_utf8(std::slice::from_raw_parts(
            v_a3.string_value.data.cast(),
            v_a3.string_value.len,
        ))
        .unwrap()
    };
    assert_eq!(a3_str, "stop");
    let (k_o3, _, v_o3) = read_child(res3, cmd3.root_value_index, 2);
    assert_eq!(k_o3, "ownerId");
    assert_eq!(v_o3.number_value, owner_id);

    unsafe {
        nux_player_step_result_free(res3);
        nux_player_free(player);
        nux_artboard_instance_free(inst);
        nux_file_free(file);
    }
}

#[test]
fn player_step_marshals_nux_haptic_host_commands_from_canvas_and_scene3d_luau() {
    use nux::engine::{
        NxcbBuilder, ObjectRef,
        scene::TYPE_LAYOUT_COMPONENT,
        scene3d::{PROP_SCENE3D_SCRIPT_ASSET_ID, TYPE_SCENE3D},
        script::{PROP_SCRIPTED_DRAWABLE_ASSET_ID, TYPE_SCRIPTED_DRAWABLE},
    };
    use nux_capi::*;

    fn compile_enveloped(source: &str) -> Vec<u8> {
        use nux_luau_compiler::functions::luau_compile::luau_compile;
        nux_luau_common::set_all_flags(true);
        let mut output_size = 0usize;
        let output = luau_compile(
            source.as_ptr().cast(),
            source.len(),
            std::ptr::null_mut(),
            &mut output_size,
        );
        assert!(!output.is_null(), "compile test luau");
        let bytes = unsafe { std::slice::from_raw_parts(output.cast::<u8>(), output_size) };
        let mut enveloped = Vec::with_capacity(1 + bytes.len());
        enveloped.push(0u8);
        enveloped.extend_from_slice(bytes);
        enveloped
    }

    let canvas_luau = r#"
        return function(context)
            local ctx = context
            local frame = 0
            return {
                init = function(self, c)
                    ctx = c
                    c:haptic("medium", 0.65)
                    return true
                end,
                advance = function(self, _dt)
                    frame = frame + 1
                    if frame == 1 then
                        ctx:haptic({ at = 15, duration = 600, intensity = 0.85 })
                    elseif frame == 2 then
                        ctx:stopHaptics()
                    end
                    return true
                end,
                draw = function(self, _renderer) end,
            }
        end
    "#;
    let scene3d_luau = r#"
        return function(scene)
            local frame = 0
            return {
                init = function(self)
                    scene:haptic({
                        { at = 25, duration = 40, intensity = 0.7 },
                        { at = 80, duration = 500, intensity = 0.9 },
                    })
                end,
                advance = function(self, _dt)
                    frame = frame + 1
                    if frame == 2 then
                        scene:stopHaptics()
                    end
                    return true
                end,
            }
        end
    "#;

    let canvas_bytes = compile_enveloped(canvas_luau);
    let scene3d_bytes = compile_enveloped(scene3d_luau);

    let callbacks = NuxRenderCallbacks::default();
    let mut file: *mut NuxFile = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_file_new_empty(200.0, 200.0, &callbacks, &mut file) },
        NuxStatus::Ok
    );
    let canvas_name = "canvas_haptic.luau";
    let scene3d_name = "scene3d_haptic.luau";
    assert_eq!(
        unsafe {
            nux_file_register_script(
                file,
                NuxStringView {
                    data: canvas_name.as_ptr().cast(),
                    len: canvas_name.len(),
                },
                canvas_bytes.as_ptr(),
                canvas_bytes.len(),
            )
        },
        NuxStatus::Ok
    );
    assert_eq!(
        unsafe {
            nux_file_register_script(
                file,
                NuxStringView {
                    data: scene3d_name.as_ptr().cast(),
                    len: scene3d_name.len(),
                },
                scene3d_bytes.as_ptr(),
                scene3d_bytes.len(),
            )
        },
        NuxStatus::Ok
    );

    const ROOT: ObjectRef = ObjectRef::Loaded(0);
    let mut mount_b = NxcbBuilder::new();
    mount_b
        .create(1, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
        .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_asset(
            ObjectRef::Id(2),
            PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            canvas_name,
        )
        .create(3, TYPE_LAYOUT_COMPONENT, Some(ROOT), None)
        .create(4, TYPE_SCENE3D, Some(ObjectRef::Id(3)), None)
        .set_asset(
            ObjectRef::Id(4),
            PROP_SCENE3D_SCRIPT_ASSET_ID,
            scene3d_name,
        );
    let mount_nxcb = mount_b.finish();

    struct DriverState {
        batches: Vec<Vec<u8>>,
        index: usize,
    }
    unsafe extern "C" fn drive_fn(
        ctx: *mut std::ffi::c_void,
        _round: *const NuxPlayerDriverRound,
        writer: *mut NuxSceneWriter,
    ) -> NuxStatus {
        let state = unsafe { &mut *ctx.cast::<DriverState>() };
        if state.index >= state.batches.len() {
            return NuxStatus::Ok;
        }
        let nxcb = &state.batches[state.index];
        state.index += 1;
        let target = NuxSceneObject {
            struct_size: u32::try_from(std::mem::size_of::<NuxSceneObject>()).unwrap(),
            local_id: 0,
            path: std::ptr::null(),
            path_len: 0,
            row_keys: std::ptr::null(),
            row_key_count: 0,
            created_id: 0,
            object_kind: NUX_SCENE_COMMAND_OBJECT_LOADED,
        };
        let mut outcome = NuxSceneCommandOutcome {
            struct_size: u32::try_from(std::mem::size_of::<NuxSceneCommandOutcome>()).unwrap(),
            refusal: 0,
            problem: 0,
            has_command_index: false,
            command_index: 0,
            has_byte_offset: false,
            byte_offset: 0,
            reason: NuxStringView::default(),
            revision: 0,
            rebuilt: false,
            created: std::ptr::null(),
            created_count: 0,
            dropped: std::ptr::null(),
            dropped_count: 0,
            moved: std::ptr::null(),
            moved_count: 0,
            played: std::ptr::null(),
            played_count: 0,
            ended: std::ptr::null(),
            ended_count: 0,
        };
        unsafe {
            nux_scene_writer_apply_commands(
                writer,
                &target,
                nxcb.as_ptr(),
                nxcb.len(),
                &mut outcome,
            )
        }
    }

    let mut inst: *mut NuxArtboardInstance = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_artboard_instance_new(file, 0, &mut inst) },
        NuxStatus::Ok
    );
    let mut player: *mut NuxPlayer = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_default(inst, &mut player) },
        NuxStatus::Ok
    );
    let mut state = DriverState {
        batches: vec![mount_nxcb],
        index: 0,
    };
    let driver = NuxPlayerDriver {
        struct_size: u32::try_from(std::mem::size_of::<NuxPlayerDriver>()).unwrap(),
        context: std::ptr::from_mut(&mut state).cast(),
        drive: Some(drive_fn),
        release: None,
    };
    assert_eq!(
        unsafe { nux_player_driver_set(player, &driver) },
        NuxStatus::Ok
    );

    let read_child = |res: *const NuxPlayerStepResult, parent_idx: usize, child_i: usize| {
        let mut child = NuxHostValueChildView::default();
        assert_eq!(
            unsafe {
                nux_player_step_result_host_value_child(res, parent_idx, child_i, &mut child)
            },
            NuxStatus::Ok
        );
        let key = if child.key.data.is_null() {
            String::new()
        } else {
            unsafe {
                std::str::from_utf8(std::slice::from_raw_parts(
                    child.key.data.cast(),
                    child.key.len,
                ))
                .unwrap()
                .to_owned()
            }
        };
        let mut val = NuxHostValueView::default();
        assert_eq!(
            unsafe { nux_player_step_result_host_value(res, child.value_index, &mut val) },
            NuxStatus::Ok
        );
        (key, child.value_index, val)
    };
    let read_str = |v: &NuxHostValueView| unsafe {
        std::str::from_utf8(std::slice::from_raw_parts(
            v.string_value.data.cast(),
            v.string_value.len,
        ))
        .unwrap()
        .to_owned()
    };

    // Step 1 (dt = 0): driver mounts both <canvas> and <scene3d> ->
    // emits 2 "nux.haptic" commands (canvas preset "medium", scene3d 2-pulse batch) with disjoint ownerIds!
    let mut res1: *mut NuxPlayerStepResult = std::ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_player_step(
                player,
                &NuxPlayerStep {
                    elapsed_seconds: 0.0,
                    ..NuxPlayerStep::default()
                },
                &mut res1,
            )
        },
        NuxStatus::Ok
    );
    let mut info1 = NuxPlayerStepInfo::default();
    assert_eq!(
        unsafe { nux_player_step_result_info(res1, &mut info1) },
        NuxStatus::Ok
    );
    assert_eq!(info1.host_command_count, 2);

    let mut canvas_owner = 0.0f64;
    let mut scene3d_owner = 0.0f64;
    for i in 0..info1.host_command_count {
        let mut cmd = NuxHostCommandView::default();
        assert_eq!(
            unsafe { nux_player_step_result_host_command(res1, i, &mut cmd) },
            NuxStatus::Ok
        );
        let cmd_name = unsafe {
            std::str::from_utf8(std::slice::from_raw_parts(cmd.name.data.cast(), cmd.name.len))
                .unwrap()
        };
        assert_eq!(cmd_name, "nux.haptic");
        let (k_action, _, v_action) = read_child(res1, cmd.root_value_index, 0);
        assert_eq!(k_action, "action");
        let action = read_str(&v_action);
        let (k_owner, _, v_owner) = read_child(res1, cmd.root_value_index, 2);
        assert_eq!(k_owner, "ownerId");
        match action.as_str() {
            "preset" => {
                canvas_owner = v_owner.number_value;
                let (k_preset, _, v_preset) = read_child(res1, cmd.root_value_index, 3);
                assert_eq!(k_preset, "preset");
                assert_eq!(read_str(&v_preset), "medium");
                let (k_int, _, v_int) = read_child(res1, cmd.root_value_index, 4);
                assert_eq!(k_int, "intensity");
                assert!((v_int.number_value - 0.65).abs() < 1e-3);
            }
            "pulses" => {
                scene3d_owner = v_owner.number_value;
                let (k_pulses, pulses_idx, v_pulses) = read_child(res1, cmd.root_value_index, 3);
                assert_eq!(k_pulses, "pulses");
                assert_eq!(v_pulses.child_count, 2);
                let (_, p0_idx, _) = read_child(res1, pulses_idx, 0);
                let (k_d0, _, v_d0) = read_child(res1, p0_idx, 0);
                assert_eq!(k_d0, "delayMs");
                assert!((v_d0.number_value - 25.0).abs() < 1e-3);
                let (_, p1_idx, _) = read_child(res1, pulses_idx, 1);
                let (k_d1, _, v_d1) = read_child(res1, p1_idx, 0);
                assert_eq!(k_d1, "delayMs");
                // Pulse 0: 25..65ms -> Pulse 1 starts at 80ms -> delayMs = 15.
                assert!((v_d1.number_value - 15.0).abs() < 1e-3);
            }
            other => panic!("unexpected action {other}"),
        }
    }
    assert!(canvas_owner >= 1.0 && scene3d_owner >= 1.0 && canvas_owner != scene3d_owner);
    unsafe { nux_player_step_result_free(res1) };

    // Step 2 (dt = 0.016s): canvas frame 1 emits 600ms delayed pulse pattern!
    let mut res2: *mut NuxPlayerStepResult = std::ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_player_step(
                player,
                &NuxPlayerStep {
                    elapsed_seconds: 0.016,
                    ..NuxPlayerStep::default()
                },
                &mut res2,
            )
        },
        NuxStatus::Ok
    );
    let mut info2 = NuxPlayerStepInfo::default();
    assert_eq!(
        unsafe { nux_player_step_result_info(res2, &mut info2) },
        NuxStatus::Ok
    );
    // Step 2 (dt = 0.016s < 35ms "heavy" preset): canvas frame 1 preempts the
    // still-active "heavy" preset with a 600ms pulse pattern -> marshals "stop"
    // followed by "pulses" for canvas_owner!
    assert_eq!(info2.host_command_count, 2);
    let mut cmd2_stop = NuxHostCommandView::default();
    assert_eq!(
        unsafe { nux_player_step_result_host_command(res2, 0, &mut cmd2_stop) },
        NuxStatus::Ok
    );
    let (k_a2_stop, _, v_a2_stop) = read_child(res2, cmd2_stop.root_value_index, 0);
    assert_eq!(k_a2_stop, "action");
    assert_eq!(read_str(&v_a2_stop), "stop");
    let (k_o2_stop, _, v_o2_stop) = read_child(res2, cmd2_stop.root_value_index, 2);
    assert_eq!(k_o2_stop, "ownerId");
    assert_eq!(v_o2_stop.number_value, canvas_owner);

    let mut cmd2 = NuxHostCommandView::default();
    assert_eq!(
        unsafe { nux_player_step_result_host_command(res2, 1, &mut cmd2) },
        NuxStatus::Ok
    );
    let (_, _, v_a2) = read_child(res2, cmd2.root_value_index, 0);
    assert_eq!(read_str(&v_a2), "pulses");
    let (_, _, v_o2) = read_child(res2, cmd2.root_value_index, 2);
    assert_eq!(v_o2.number_value, canvas_owner);
    unsafe { nux_player_step_result_free(res2) };

    // Step 3 (dt = 0.016s): both canvas and scene3d call stopHaptics() -> 2 "stop" host commands!
    let mut res3: *mut NuxPlayerStepResult = std::ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_player_step(
                player,
                &NuxPlayerStep {
                    elapsed_seconds: 0.016,
                    ..NuxPlayerStep::default()
                },
                &mut res3,
            )
        },
        NuxStatus::Ok
    );
    let mut info3 = NuxPlayerStepInfo::default();
    assert_eq!(
        unsafe { nux_player_step_result_info(res3, &mut info3) },
        NuxStatus::Ok
    );
    assert_eq!(info3.host_command_count, 2);
    let mut stopped_owners = Vec::new();
    for i in 0..info3.host_command_count {
        let mut cmd = NuxHostCommandView::default();
        assert_eq!(
            unsafe { nux_player_step_result_host_command(res3, i, &mut cmd) },
            NuxStatus::Ok
        );
        let (_, _, v_a) = read_child(res3, cmd.root_value_index, 0);
        assert_eq!(read_str(&v_a), "stop");
        let (_, _, v_o) = read_child(res3, cmd.root_value_index, 2);
        stopped_owners.push(v_o.number_value);
    }
    assert!(stopped_owners.contains(&canvas_owner));
    assert!(stopped_owners.contains(&scene3d_owner));

    unsafe {
        nux_player_step_result_free(res3);
        nux_player_free(player);
        nux_artboard_instance_free(inst);
        nux_file_free(file);
    }
}
