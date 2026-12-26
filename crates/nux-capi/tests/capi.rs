#![allow(
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    reason = "FFI integration fixtures use bounded test counters and literal CString values"
)]

use nux_capi::{
    NUX_CAPI_ABI_VERSION, NuxArtboardInstance, NuxFile, NuxRenderCallbacks, NuxRuntimeInfo,
    NuxStateMachineInstance, NuxStatus, NuxStringView, nux_artboard_instance_advance,
    nux_artboard_instance_draw, nux_artboard_instance_free, nux_artboard_instance_new,
    nux_capi_abi_version, nux_capi_require_abi, nux_capi_runtime_info,
    nux_file_artboard_animation_count, nux_file_artboard_count, nux_file_artboard_name,
    nux_file_artboard_state_machine_count, nux_file_artboard_state_machine_name, nux_file_free,
    nux_file_new_empty, nux_state_machine_instance_new, nux_state_machine_instance_new_default,
    nux_state_machine_instance_pointer_down, nux_state_machine_instance_pointer_move,
    nux_state_machine_instance_pointer_up, nux_state_machine_instance_set_bool,
};
use std::ffi::{CString, c_void};

fn new_empty_file() -> *mut NuxFile {
    new_empty_file_with_callbacks(&NuxRenderCallbacks::default())
}

fn new_empty_file_with_callbacks(callbacks: &NuxRenderCallbacks) -> *mut NuxFile {
    let mut file: *mut NuxFile = std::ptr::null_mut();
    let status = unsafe { nux_file_new_empty(320.0, 240.0, callbacks, &mut file) };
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
fn c_api_creates_empty_file_and_exposes_artboard_metadata() {
    let file = new_empty_file();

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
    assert_eq!(string_view_to_owned(name), "main");

    let mut animation_count = usize::MAX;
    let status = unsafe { nux_file_artboard_animation_count(file, 0, &mut animation_count) };
    assert_eq!(status, NuxStatus::Ok);
    assert_eq!(animation_count, 0);

    let mut state_machine_count = usize::MAX;
    let status =
        unsafe { nux_file_artboard_state_machine_count(file, 0, &mut state_machine_count) };
    assert_eq!(status, NuxStatus::Ok);
    assert_eq!(state_machine_count, 1);

    let sm_status = unsafe { nux_file_artboard_state_machine_name(file, 0, 0, &mut name) };
    assert_eq!(sm_status, NuxStatus::Ok);
    assert_eq!(string_view_to_owned(name), "main");

    let missing_sm = unsafe { nux_file_artboard_state_machine_name(file, 0, 99, &mut name) };
    assert_eq!(missing_sm, NuxStatus::NotFound);

    let missing = unsafe { nux_file_artboard_name(file, 99, &mut name) };
    assert_eq!(missing, NuxStatus::NotFound);

    unsafe {
        nux_file_free(file);
    }
}

#[test]
fn c_api_rejects_null_arguments_without_writing_handles() {
    let callbacks = NuxRenderCallbacks::default();
    let status = unsafe { nux_file_new_empty(320.0, 240.0, &callbacks, std::ptr::null_mut()) };
    assert_eq!(status, NuxStatus::NullArgument);

    let mut file: *mut NuxFile = std::ptr::dangling_mut();
    let status = unsafe { nux_file_new_empty(320.0, 240.0, std::ptr::null(), &mut file) };
    assert_eq!(status, NuxStatus::NullArgument);
    assert!(file.is_null());
}

#[derive(Default)]
struct RenderCounters {
    next_handle: u64,
    made: usize,
    released: usize,
    saves: usize,
    restores: usize,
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

unsafe extern "C" fn counting_save(user_data: *mut c_void) {
    unsafe { counters(user_data) }.saves += 1;
}

unsafe extern "C" fn counting_restore(user_data: *mut c_void) {
    unsafe { counters(user_data) }.restores += 1;
}

fn populate_solid_rect(instance: *mut NuxArtboardInstance) {
    use nux_capi::{
        NUX_SCENE_COMMAND_OBJECT_LOADED, NUX_SCENE_COMMAND_SCHEMA_DIGEST, NuxPlayer,
        NuxPlayerDriver, NuxPlayerDriverRound, NuxPlayerStep, NuxPlayerStepResult,
        NuxSceneCommandOutcome, NuxSceneObject, NuxSceneWriter, nux_player_driver_clear,
        nux_player_driver_set, nux_player_free, nux_player_new_static, nux_player_step,
        nux_player_step_result_free, nux_scene_writer_apply_commands,
    };

    unsafe extern "C" fn drive(
        context: *mut c_void,
        round: *const NuxPlayerDriverRound,
        writer: *mut NuxSceneWriter,
    ) -> NuxStatus {
        let applied = unsafe { &mut *context.cast::<bool>() };
        if unsafe { (*round).index } != 0 || *applied {
            return NuxStatus::Ok;
        }
        *applied = true;
        let bytes = runtime_test_support::nxcb_wire::solid_rect_batch(
            NUX_SCENE_COMMAND_SCHEMA_DIGEST,
            80.0,
            40.0,
            0xff11_2233,
        );
        let mut root: NuxSceneObject = unsafe { std::mem::zeroed() };
        root.struct_size = std::mem::size_of::<NuxSceneObject>() as u32;
        root.object_kind = NUX_SCENE_COMMAND_OBJECT_LOADED;
        root.local_id = 0;
        let mut outcome: NuxSceneCommandOutcome = unsafe { std::mem::zeroed() };
        outcome.struct_size = std::mem::size_of::<NuxSceneCommandOutcome>() as u32;
        unsafe {
            nux_scene_writer_apply_commands(
                writer,
                &root,
                bytes.as_ptr(),
                bytes.len(),
                &mut outcome,
            )
        }
    }

    let mut player: *mut NuxPlayer = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_static(instance, &mut player) },
        NuxStatus::Ok
    );
    let mut applied = false;
    let driver = NuxPlayerDriver {
        struct_size: std::mem::size_of::<NuxPlayerDriver>() as u32,
        context: std::ptr::from_mut(&mut applied).cast(),
        drive: Some(drive),
        release: None,
    };
    assert_eq!(
        unsafe { nux_player_driver_set(player, &driver) },
        NuxStatus::Ok
    );
    let mut step_result: *mut NuxPlayerStepResult = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_step(player, &NuxPlayerStep::default(), &mut step_result) },
        NuxStatus::Ok
    );
    assert_eq!(
        unsafe { nux_player_step_result_free(step_result) },
        NuxStatus::Ok
    );
    assert_eq!(unsafe { nux_player_driver_clear(player) }, NuxStatus::Ok);
    assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
    assert!(applied);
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
        save: Some(counting_save),
        restore: Some(counting_restore),
        ..NuxRenderCallbacks::default()
    };
    let file = new_empty_file_with_callbacks(&callbacks);
    let mut instance: *mut NuxArtboardInstance = std::ptr::null_mut();
    let status = unsafe { nux_artboard_instance_new(file, 0, &mut instance) };
    assert_eq!(status, NuxStatus::Ok);
    populate_solid_rect(instance);
    let status = unsafe { nux_artboard_instance_advance(instance, 0.0, std::ptr::null_mut()) };
    assert_eq!(status, NuxStatus::Ok);

    let status = unsafe { nux_artboard_instance_draw(instance) };
    assert_eq!(status, NuxStatus::Ok);
    assert!(counters_data.saves > 0);
    assert_eq!(counters_data.saves, counters_data.restores);
    assert!(counters_data.made > 0);

    unsafe {
        nux_artboard_instance_free(instance);
        nux_file_free(file);
        assert_eq!(
            counters_data.made, counters_data.released,
            "every created render object must be released exactly once"
        );
    }
}

#[test]
fn c_api_draw_with_empty_vtable_behaves_like_null_renderer() {
    let file = new_empty_file();
    let mut instance: *mut NuxArtboardInstance = std::ptr::null_mut();
    let status = unsafe { nux_artboard_instance_new(file, 0, &mut instance) };
    assert_eq!(status, NuxStatus::Ok);

    let status = unsafe { nux_artboard_instance_draw(instance) };
    assert_eq!(status, NuxStatus::Ok);

    unsafe {
        nux_artboard_instance_free(instance);
        nux_file_free(file);
    }
}

#[test]
fn c_api_instance_functions_reject_null_arguments() {
    let file = new_empty_file();

    let status = unsafe { nux_artboard_instance_new(file, 0, std::ptr::null_mut()) };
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

    assert_eq!(
        unsafe { nux_artboard_instance_new(file, 0, &mut instance) },
        NuxStatus::Ok
    );
    assert_eq!(
        unsafe { nux_state_machine_instance_new_default(instance, &mut state_machine) },
        NuxStatus::NotFound
    );
    assert!(state_machine.is_null());

    let name = CString::new("bool").unwrap();
    let status =
        unsafe { nux_state_machine_instance_set_bool(std::ptr::null_mut(), name.as_ptr(), true) };
    assert_eq!(status, NuxStatus::NullArgument);

    unsafe {
        nux_artboard_instance_free(instance);
        nux_file_free(file);
    }
}

#[test]
fn c_api_pointer_events_reject_null_arguments() {
    let file = new_empty_file();
    let mut instance: *mut NuxArtboardInstance = std::ptr::null_mut();
    let status = unsafe { nux_artboard_instance_new(file, 0, &mut instance) };
    assert_eq!(status, NuxStatus::Ok);

    let mut hit = true;
    let status = unsafe {
        nux_state_machine_instance_pointer_down(
            std::ptr::null_mut(),
            std::ptr::null_mut(),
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
        NUX_PLAYER_POINTER_KIND_DOWN, NUX_PLAYER_POINTER_KIND_MOVE, NUX_PLAYER_POINTER_KIND_UP,
        NUX_SCENE_COMMAND_OBJECT_LOADED, NuxPlayer, NuxPlayerDriver, NuxPlayerDriverRound,
        NuxPlayerPointerEvent, NuxPlayerSchedulingInfo, NuxPlayerStep, NuxPlayerStepResult,
        NuxSceneCommandOutcome, NuxSceneObject, NuxSceneWriter, nux_file_new_empty,
        nux_file_register_model3d, nux_file_register_shader, nux_player_driver_set,
        nux_player_free, nux_player_new_default, nux_player_set_reduce_motion, nux_player_step,
        nux_player_step_result_free, nux_player_step_result_scheduling,
        nux_scene_writer_apply_commands,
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

    // Valid GLB registers cleanly.
    assert_eq!(
        unsafe { nux_file_register_model3d(file, name_view, glb.as_ptr(), glb.len()) },
        NuxStatus::Ok
    );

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
        .set_asset(ObjectRef::Id(4), PROP_SCENE3D_SCRIPT_ASSET_ID, scene3d_name);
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
            std::str::from_utf8(std::slice::from_raw_parts(
                cmd.name.data.cast(),
                cmd.name.len,
            ))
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

#[test]
fn custom_appearance_input_change_and_submit_bridge_through_player_driver() {
    use nux_capi::{
        NUX_PLAYER_FOCUS_KIND_KEY, NUX_PLAYER_POINTER_KIND_DOWN, NUX_PLAYER_POINTER_KIND_MOVE,
        NUX_PLAYER_POINTER_KIND_UP, NUX_PLAYER_PRESS_SLIDE, NUX_PLAYER_PRESS_TAP,
        NUX_PLAYER_TEXT_EDIT_FOCUS, NUX_PLAYER_TEXT_EDIT_REPLACE, NUX_SCENE_COMMAND_OBJECT_ID,
        NuxArtboardInstance, NuxFile, NuxPlayer, NuxPlayerDriver, NuxPlayerDriverReport,
        NuxPlayerDriverRound, NuxPlayerFocusInput, NuxPlayerPointerEvent, NuxPlayerPress,
        NuxPlayerSchedulingInfo, NuxPlayerStep, NuxPlayerStepInfo, NuxPlayerStepResult,
        NuxPlayerTextEdit, NuxRenderCallbacks, NuxSceneObject, NuxSceneWriter, NuxSemanticNodeView,
        NuxSemanticSnapshot, NuxSemanticSnapshotInfo, NuxStatus, NuxStringView,
        nux_artboard_instance_free, nux_artboard_instance_new, nux_file_free, nux_file_new_empty,
        nux_player_acknowledge_presented, nux_player_driver_set, nux_player_enable_semantics,
        nux_player_free, nux_player_new_default, nux_player_scene_text_copy,
        nux_player_semantic_snapshot, nux_player_step, nux_player_step_result_free,
        nux_player_step_result_info, nux_player_step_result_press,
        nux_player_step_result_scheduling, nux_scene_writer_apply_commands,
        nux_scene_writer_mount_row, nux_scene_writer_mount_row_from, nux_scene_writer_move_row,
        nux_scene_writer_remove_row, nux_scene_writer_reset, nux_scene_writer_set_bool,
        nux_scene_writer_set_color, nux_scene_writer_set_number,
        nux_scene_writer_set_row_input_number, nux_scene_writer_set_text,
        nux_scene_writer_set_unsigned, nux_semantic_snapshot_free, nux_semantic_snapshot_info,
        nux_semantic_snapshot_node,
    };
    use nux_machine_capi::{
        NUX_MACHINE_OK, NuxMachineDrawnField, NuxMachinePlayerDriver, NuxMachineSceneWriterCalls,
        NuxMachineSession, NuxMachineStr, nux_machine_presented, nux_machine_presented_count,
        nux_machine_scene_drawn_field, nux_machine_scene_drawn_field_count,
        nux_machine_scene_driver, nux_machine_session_free, nux_machine_session_open,
        nux_machine_start,
    };
    use primer_compile::Header;
    use primer_folder::{Compiled, Folder};
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::ptr;
    use std::rc::Rc;

    const SOURCE: &str = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state email = \"\"
  state submitted = \"\"
  state taps = 0
  state volume = 20

  action set_email(v: string)
    email = v

  action on_submit
    submitted = email

  action on_tap
    taps = taps + 1

  action set_volume(v: number)
    volume = v

  view
    column gap=12 padding=24
      input id=\"email_field\" appearance=\"custom\" placeholder=\"Enter email\" value=email change=set_email submit=on_submit label=\"Email\" height=44
      if email == \"\"
        text \"Type your email\" id=\"hint\"
      text `echo:${email}` id=\"echo\"
      text `submitted:${submitted}` id=\"submitted\"
      button id=\"tap_btn\" press=on_tap label=\"Tap\" height=40
      slider id=\"sld\" value=volume min=0 max=100 step=5 change=set_volume label=\"Volume\" width=200 height=32
";

    let files = [("main.pr", SOURCE)];
    let header = Header {
        app: "app",
        experience: "custom-field-bridge",
        version: 1,
    };
    let built = match primer_folder::compile(&Folder {
        root: "main",
        header,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("primer compile refused:\n{}", refused.text(&files)),
    };

    // Open a real nux-machine session and start the experience.
    let mut session: *mut NuxMachineSession = ptr::null_mut();
    let mut plan_name = 0u64;
    let mut err_buf = vec![0u8; 4096];
    let mut err_len = 0usize;
    let open_status = unsafe {
        nux_machine_session_open(
            built.plan.as_ptr(),
            built.plan.len(),
            &mut session,
            &mut plan_name,
            err_buf.as_mut_ptr(),
            err_buf.len(),
            &mut err_len,
        )
    };
    assert_eq!(
        open_status,
        NUX_MACHINE_OK,
        "session open failed: {}",
        String::from_utf8_lossy(&err_buf[..err_len])
    );
    let mut declined = NuxMachineStr {
        ptr: ptr::null(),
        len: 0,
    };
    let start_ev = b"started";
    assert_eq!(
        unsafe {
            nux_machine_start(
                session,
                NuxMachineStr {
                    ptr: start_ev.as_ptr(),
                    len: start_ev.len(),
                },
                1_000,
                &mut declined,
            )
        },
        NUX_MACHINE_OK
    );

    let mut presented_count = 0usize;
    assert_eq!(
        unsafe { nux_machine_presented_count(session, &mut presented_count) },
        NUX_MACHINE_OK
    );
    assert_eq!(presented_count, 1);
    let (mut journey, mut instance, mut presentation) = (0u64, 0u64, 0u32);
    let mut route = NuxMachineStr {
        ptr: ptr::null(),
        len: 0,
    };
    assert_eq!(
        unsafe {
            nux_machine_presented(
                session,
                0,
                &mut journey,
                &mut instance,
                &mut route,
                &mut presentation,
            )
        },
        NUX_MACHINE_OK
    );

    // Wire the exact C-ABI scene writer table used by native hosts.
    let writer_calls = unsafe {
        NuxMachineSceneWriterCalls {
            set_number: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    u16,
                    f32,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_set_number)),
            set_unsigned: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    u16,
                    u32,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_set_unsigned)),
            set_bool: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    u16,
                    bool,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_set_bool)),
            set_color: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    u16,
                    u32,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_set_color)),
            set_text: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    u16,
                    NuxStringView,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_set_text)),
            reset: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_reset)),
            mount_row: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    nux_capi::NuxByteView,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_mount_row)),
            remove_row: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    nux_capi::NuxByteView,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_remove_row)),
            move_row: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    nux_capi::NuxByteView,
                    usize,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_move_row)),
            mount_row_from: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    nux_capi::NuxByteView,
                    u32,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_mount_row_from)),
            set_row_input_number: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    nux_capi::NuxByteView,
                    NuxStringView,
                    f32,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_set_row_input_number)),
            apply_commands: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    *const u8,
                    usize,
                    *mut nux_capi::NuxSceneCommandOutcome,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_apply_commands)),
        }
    };

    let mut machine_driver = NuxMachinePlayerDriver {
        struct_size: 0,
        context: ptr::null_mut(),
        drive: None,
        release: None,
    };
    assert_eq!(
        unsafe {
            nux_machine_scene_driver(
                session,
                journey,
                instance,
                &writer_calls,
                &mut machine_driver,
            )
        },
        NUX_MACHINE_OK
    );

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct RecordedReport {
        core_type: u32,
        name: String,
        has_created_target: bool,
        created_target_id: u64,
        has_field_text: bool,
        field_text: String,
    }

    struct SpyDriver {
        inner: NuxMachinePlayerDriver,
        seen: Rc<RefCell<Vec<RecordedReport>>>,
    }

    unsafe extern "C" fn spy_drive(
        ctx: *mut c_void,
        round: *const NuxPlayerDriverRound,
        writer: *mut NuxSceneWriter,
    ) -> NuxStatus {
        let spy = unsafe { &*ctx.cast::<SpyDriver>() };
        let r = unsafe { &*round };
        {
            let mut seen = spy.seen.borrow_mut();
            for i in 0..r.report_count {
                let rep = unsafe {
                    &*r.reports
                        .cast::<u8>()
                        .add(i * r.report_stride)
                        .cast::<NuxPlayerDriverReport>()
                };
                let name = if rep.name.data.is_null() {
                    String::new()
                } else {
                    let bytes = unsafe {
                        std::slice::from_raw_parts(rep.name.data.cast::<u8>(), rep.name.len)
                    };
                    String::from_utf8(bytes.to_vec()).expect("utf8 report name")
                };
                let field_text = if rep.field_text.data.is_null() {
                    assert_eq!(rep.field_text.len, 0);
                    String::new()
                } else {
                    let bytes = unsafe {
                        std::slice::from_raw_parts(
                            rep.field_text.data.cast::<u8>(),
                            rep.field_text.len,
                        )
                    };
                    String::from_utf8(bytes.to_vec()).expect("utf8 field text")
                };
                seen.push(RecordedReport {
                    core_type: rep.event_core_type,
                    name,
                    has_created_target: rep.has_created_target,
                    created_target_id: rep.created_target_id,
                    has_field_text: rep.has_field_text,
                    field_text,
                });
            }
        }
        let drive_fn = spy.inner.drive.expect("machine driver drive fn");
        let code = unsafe { drive_fn(spy.inner.context, round.cast(), writer.cast()) };
        if code == 0 {
            NuxStatus::Ok
        } else {
            NuxStatus::RuntimeError
        }
    }

    unsafe extern "C" fn spy_release(ctx: *mut c_void) {
        let spy = unsafe { Box::from_raw(ctx.cast::<SpyDriver>()) };
        if let Some(release_fn) = spy.inner.release {
            unsafe { release_fn(spy.inner.context) };
        }
    }

    let seen = Rc::new(RefCell::new(Vec::<RecordedReport>::new()));
    let spy_ptr = Box::into_raw(Box::new(SpyDriver {
        inner: machine_driver,
        seen: Rc::clone(&seen),
    }));

    // Create empty-surface NuxPlayer (390x844 logical viewport), enable semantics, attach driver.
    let callbacks = NuxRenderCallbacks::default();
    let mut file: *mut NuxFile = ptr::null_mut();
    assert_eq!(
        unsafe { nux_file_new_empty(390.0, 844.0, &callbacks, &mut file) },
        NuxStatus::Ok
    );
    let mut inst: *mut NuxArtboardInstance = ptr::null_mut();
    assert_eq!(
        unsafe { nux_artboard_instance_new(file, 0, &mut inst) },
        NuxStatus::Ok
    );
    let mut player: *mut NuxPlayer = ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_default(inst, &mut player) },
        NuxStatus::Ok
    );
    assert_eq!(
        unsafe { nux_player_enable_semantics(player) },
        NuxStatus::Ok
    );

    let driver_table = NuxPlayerDriver {
        struct_size: u32::try_from(std::mem::size_of::<NuxPlayerDriver>()).unwrap(),
        context: spy_ptr.cast(),
        drive: Some(spy_drive),
        release: Some(spy_release),
    };
    assert_eq!(
        unsafe { nux_player_driver_set(player, &driver_table) },
        NuxStatus::Ok
    );

    let created_obj = |created_id: u64| NuxSceneObject {
        struct_size: u32::try_from(std::mem::size_of::<NuxSceneObject>()).unwrap(),
        local_id: 0,
        path: ptr::null(),
        path_len: 0,
        row_keys: ptr::null(),
        row_key_count: 0,
        created_id,
        object_kind: NUX_SCENE_COMMAND_OBJECT_ID,
    };

    let read_scene_text = |player: *const NuxPlayer,
                           step_res: *const NuxPlayerStepResult,
                           created_id: u64|
     -> String {
        let obj = created_obj(created_id);
        let mut len = 0usize;
        assert_eq!(
            unsafe {
                nux_player_scene_text_copy(player, step_res, &obj, ptr::null_mut(), 0, &mut len)
            },
            NuxStatus::Ok
        );
        let mut buf = vec![0u8; len];
        if len > 0 {
            let mut written = 0usize;
            assert_eq!(
                unsafe {
                    nux_player_scene_text_copy(
                        player,
                        step_res,
                        &obj,
                        buf.as_mut_ptr(),
                        buf.len(),
                        &mut written,
                    )
                },
                NuxStatus::Ok
            );
            assert_eq!(written, len);
        }
        String::from_utf8(buf).expect("utf8 scene text")
    };

    struct SemNode {
        label: String,
        min_x: f32,
        min_y: f32,
        max_x: f32,
        max_y: f32,
    }

    let read_semantics = |player: *mut NuxPlayer,
                          step_res: *const NuxPlayerStepResult|
     -> Vec<SemNode> {
        let mut sched = NuxPlayerSchedulingInfo::default();
        assert_eq!(
            unsafe { nux_player_step_result_scheduling(step_res, &mut sched) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { nux_player_acknowledge_presented(player, sched.render_revision) },
            NuxStatus::Ok
        );
        let mut snap: *mut NuxSemanticSnapshot = ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_semantic_snapshot(player, &mut snap) },
            NuxStatus::Ok
        );
        let mut info = NuxSemanticSnapshotInfo {
            struct_size: u32::try_from(std::mem::size_of::<NuxSemanticSnapshotInfo>()).unwrap(),
            render_revision: 0,
            tree_version: 0,
            node_count: 0,
            scroll_region_count: 0,
        };
        assert_eq!(
            unsafe { nux_semantic_snapshot_info(snap, &mut info) },
            NuxStatus::Ok
        );
        let mut nodes = Vec::with_capacity(info.node_count);
        for i in 0..info.node_count {
            let mut view = NuxSemanticNodeView {
                struct_size: u32::try_from(std::mem::size_of::<NuxSemanticNodeView>()).unwrap(),
                ..NuxSemanticNodeView::default()
            };
            assert_eq!(
                unsafe { nux_semantic_snapshot_node(snap, i, &mut view) },
                NuxStatus::Ok
            );
            let sv = |s: NuxStringView| -> String {
                if s.data.is_null() || s.len == 0 {
                    String::new()
                } else {
                    let bytes = unsafe { std::slice::from_raw_parts(s.data.cast::<u8>(), s.len) };
                    String::from_utf8(bytes.to_vec()).expect("utf8 semantic string")
                }
            };
            nodes.push(SemNode {
                label: sv(view.label),
                min_x: view.min_x,
                min_y: view.min_y,
                max_x: view.max_x,
                max_y: view.max_y,
            });
        }
        assert_eq!(unsafe { nux_semantic_snapshot_free(snap) }, NuxStatus::Ok);
        nodes
    };

    // 1. Initial mount step.
    let mut res0: *mut NuxPlayerStepResult = ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_player_step(
                player,
                &NuxPlayerStep {
                    elapsed_seconds: 0.016,
                    ..NuxPlayerStep::default()
                },
                &mut res0,
            )
        },
        NuxStatus::Ok
    );

    // Inspect the custom drawn field from nux-machine-capi.
    let mut drawn_count = 0usize;
    assert_eq!(
        unsafe {
            nux_machine_scene_drawn_field_count(session, journey, instance, &mut drawn_count)
        },
        NUX_MACHINE_OK
    );
    assert_eq!(drawn_count, 1);
    let mut drawn: NuxMachineDrawnField = unsafe { std::mem::zeroed() };
    drawn.struct_size = u32::try_from(std::mem::size_of::<NuxMachineDrawnField>()).unwrap();
    assert_eq!(
        unsafe { nux_machine_scene_drawn_field(session, journey, instance, 0, &mut drawn) },
        NUX_MACHINE_OK
    );
    assert_ne!(drawn.field_created_id, 0);
    assert_eq!(drawn.has_placeholder, 1);
    assert_ne!(drawn.placeholder_created_id, 0);

    let field_id = drawn.field_created_id;
    let placeholder_id = drawn.placeholder_created_id;

    // Initial state: placeholder is "Enter email", hint is mounted, echo & submitted are empty.
    assert_eq!(read_scene_text(player, res0, field_id), "");
    assert_eq!(read_scene_text(player, res0, placeholder_id), "Enter email");
    let sem0 = read_semantics(player, res0);
    assert!(
        sem0.iter().any(|n| n.label == "Type your email"),
        "expected initial hint mounted in semantics"
    );
    assert!(sem0.iter().any(|n| n.label == "echo:"));
    assert!(sem0.iter().any(|n| n.label == "submitted:"));
    assert_eq!(unsafe { nux_player_step_result_free(res0) }, NuxStatus::Ok);

    // 2. Focus + EngineTextEdit::replace("a@b.com") in a SINGLE frame:
    //    `change=` must fire in the same frame, updating `email`, clearing placeholder to "",
    //    and unmounting the `if email == ""` hint!
    seen.borrow_mut().clear();
    let typed = b"a@b.com";
    let edits_type = [
        NuxPlayerTextEdit {
            target: created_obj(field_id),
            kind: NUX_PLAYER_TEXT_EDIT_FOCUS,
            ..NuxPlayerTextEdit::default()
        },
        NuxPlayerTextEdit {
            target: created_obj(field_id),
            kind: NUX_PLAYER_TEXT_EDIT_REPLACE,
            range_start: 0,
            range_end: 0,
            text: NuxStringView {
                data: typed.as_ptr().cast(),
                len: typed.len(),
            },
            ..NuxPlayerTextEdit::default()
        },
    ];
    let mut res1: *mut NuxPlayerStepResult = ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_player_step(
                player,
                &NuxPlayerStep {
                    elapsed_seconds: 0.016,
                    text_edits: edits_type.as_ptr(),
                    text_edit_count: edits_type.len(),
                    ..NuxPlayerStep::default()
                },
                &mut res1,
            )
        },
        NuxStatus::Ok
    );
    assert_eq!(
        *seen.borrow(),
        vec![RecordedReport {
            core_type: 128,
            name: "change".to_owned(),
            has_created_target: true,
            created_target_id: field_id,
            has_field_text: true,
            field_text: "a@b.com".to_owned(),
        }]
    );
    assert_eq!(read_scene_text(player, res1, field_id), "a@b.com");
    assert_eq!(
        read_scene_text(player, res1, placeholder_id),
        "",
        "placeholder must clear to empty string in the same frame"
    );
    let sem1 = read_semantics(player, res1);
    assert!(
        sem1.iter().any(|n| n.label == "echo:a@b.com"),
        "email state must update in the same frame"
    );
    assert!(
        !sem1.iter().any(|n| n.label == "Type your email"),
        "if email == \"\" hint must unmount in the same frame"
    );
    assert_eq!(unsafe { nux_player_step_result_free(res1) }, NuxStatus::Ok);

    // 3. Clear text back to "" in a SINGLE frame:
    //    `change=""` must fire, placeholder must reappear as "Enter email", and hint must remount!
    seen.borrow_mut().clear();
    let edits_clear = [NuxPlayerTextEdit {
        target: created_obj(field_id),
        kind: NUX_PLAYER_TEXT_EDIT_REPLACE,
        range_start: 0,
        range_end: u32::try_from(typed.len()).unwrap(),
        text: NuxStringView::default(),
        ..NuxPlayerTextEdit::default()
    }];
    let mut res2: *mut NuxPlayerStepResult = ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_player_step(
                player,
                &NuxPlayerStep {
                    elapsed_seconds: 0.016,
                    text_edits: edits_clear.as_ptr(),
                    text_edit_count: edits_clear.len(),
                    ..NuxPlayerStep::default()
                },
                &mut res2,
            )
        },
        NuxStatus::Ok
    );
    assert_eq!(
        *seen.borrow(),
        vec![RecordedReport {
            core_type: 128,
            name: "change".to_owned(),
            has_created_target: true,
            created_target_id: field_id,
            has_field_text: true,
            field_text: String::new(),
        }]
    );
    assert_eq!(read_scene_text(player, res2, field_id), "");
    assert_eq!(
        read_scene_text(player, res2, placeholder_id),
        "Enter email",
        "placeholder must reappear when field is cleared back to empty"
    );
    let sem2 = read_semantics(player, res2);
    assert!(sem2.iter().any(|n| n.label == "echo:"));
    assert!(
        sem2.iter().any(|n| n.label == "Type your email"),
        "if email == \"\" hint must remount when cleared"
    );
    assert_eq!(unsafe { nux_player_step_result_free(res2) }, NuxStatus::Ok);

    // 4. Type "hi@nux.dev", then trigger EngineFocusInput::Submit (GLFW Enter = 257):
    //    `submit=` must fire in the same frame and copy `email` into `submitted`!
    let typed2 = b"hi@nux.dev";
    let edits_type2 = [NuxPlayerTextEdit {
        target: created_obj(field_id),
        kind: NUX_PLAYER_TEXT_EDIT_REPLACE,
        range_start: 0,
        range_end: 0,
        text: NuxStringView {
            data: typed2.as_ptr().cast(),
            len: typed2.len(),
        },
        ..NuxPlayerTextEdit::default()
    }];
    let mut res3: *mut NuxPlayerStepResult = ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_player_step(
                player,
                &NuxPlayerStep {
                    elapsed_seconds: 0.016,
                    text_edits: edits_type2.as_ptr(),
                    text_edit_count: edits_type2.len(),
                    ..NuxPlayerStep::default()
                },
                &mut res3,
            )
        },
        NuxStatus::Ok
    );
    assert_eq!(unsafe { nux_player_step_result_free(res3) }, NuxStatus::Ok);

    seen.borrow_mut().clear();
    let submit_key = [NuxPlayerFocusInput {
        kind: NUX_PLAYER_FOCUS_KIND_KEY,
        key_code: 257, // GLFW Enter -> EngineFocusInput::Submit
        modifiers: 0,
        pressed: 1,
        repeat: 0,
        text: NuxStringView::default(),
    }];
    let mut res4: *mut NuxPlayerStepResult = ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_player_step(
                player,
                &NuxPlayerStep {
                    elapsed_seconds: 0.016,
                    focus_inputs: submit_key.as_ptr(),
                    focus_input_count: submit_key.len(),
                    ..NuxPlayerStep::default()
                },
                &mut res4,
            )
        },
        NuxStatus::Ok
    );
    assert_eq!(
        *seen.borrow(),
        vec![RecordedReport {
            core_type: 128,
            name: "submit".to_owned(),
            has_created_target: true,
            created_target_id: field_id,
            has_field_text: false,
            field_text: String::new(),
        }]
    );
    let sem4 = read_semantics(player, res4);
    assert!(
        sem4.iter().any(|n| n.label == "submitted:hi@nux.dev"),
        "submit= handler must update submitted state in the same frame"
    );
    assert_eq!(unsafe { nux_player_step_result_free(res4) }, NuxStatus::Ok);

    // 5. Verify Tap (button) and Slide (slider) flow ONLY through `nux_player_step_result_press`
    //    and are NOT emitted through `NuxPlayerDriver` (zero double delivery).
    let tap_node = sem4
        .iter()
        .find(|n| n.label == "Tap")
        .expect("Tap button semantic node");
    let tap_cx = (tap_node.min_x + tap_node.max_x) * 0.5;
    let tap_cy = (tap_node.min_y + tap_node.max_y) * 0.5;

    seen.borrow_mut().clear();
    let tap_pointers = [
        NuxPlayerPointerEvent {
            kind: NUX_PLAYER_POINTER_KIND_DOWN,
            x: tap_cx,
            y: tap_cy,
            pointer_id: 0,
            timestamp_seconds: 1.0,
        },
        NuxPlayerPointerEvent {
            kind: NUX_PLAYER_POINTER_KIND_UP,
            x: tap_cx,
            y: tap_cy,
            pointer_id: 0,
            timestamp_seconds: 1.016,
        },
    ];
    let mut res5: *mut NuxPlayerStepResult = ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_player_step(
                player,
                &NuxPlayerStep {
                    elapsed_seconds: 0.016,
                    pointers: tap_pointers.as_ptr(),
                    pointer_count: tap_pointers.len(),
                    ..NuxPlayerStep::default()
                },
                &mut res5,
            )
        },
        NuxStatus::Ok
    );
    let mut tap_info = NuxPlayerStepInfo::default();
    assert_eq!(
        unsafe { nux_player_step_result_info(res5, &mut tap_info) },
        NuxStatus::Ok
    );
    assert!(
        (0..tap_info.press_count).any(|i| {
            let mut p = NuxPlayerPress {
                struct_size: u32::try_from(std::mem::size_of::<NuxPlayerPress>()).unwrap(),
                kind: 0,
                object: nux_capi::NuxSceneCommandObject::default(),
                has_text: false,
                text: NuxStringView::default(),
                path: ptr::null(),
                path_len: 0,
                row_keys: ptr::null(),
                row_key_count: 0,
                value: 0.0,
            };
            let st = unsafe { nux_player_step_result_press(res5, i, &mut p) };
            st == NuxStatus::Ok && p.kind == NUX_PLAYER_PRESS_TAP
        }),
        "expected NUX_PLAYER_PRESS_TAP in step result presses"
    );
    assert!(
        seen.borrow().is_empty(),
        "Tap must NOT be forwarded through NuxPlayerDriver, saw {:?}",
        *seen.borrow()
    );
    assert_eq!(unsafe { nux_player_step_result_free(res5) }, NuxStatus::Ok);

    let slider_node = sem4
        .iter()
        .find(|n| n.label == "Volume")
        .expect("Volume slider semantic node");
    let sld_w = slider_node.max_x - slider_node.min_x;
    let sld_cy = (slider_node.min_y + slider_node.max_y) * 0.5;

    seen.borrow_mut().clear();
    let slide_pointers = [
        NuxPlayerPointerEvent {
            kind: NUX_PLAYER_POINTER_KIND_DOWN,
            x: slider_node.min_x + sld_w * 0.50,
            y: sld_cy,
            pointer_id: 0,
            timestamp_seconds: 2.0,
        },
        NuxPlayerPointerEvent {
            kind: NUX_PLAYER_POINTER_KIND_MOVE,
            x: slider_node.min_x + sld_w * 0.75,
            y: sld_cy,
            pointer_id: 0,
            timestamp_seconds: 2.016,
        },
        NuxPlayerPointerEvent {
            kind: NUX_PLAYER_POINTER_KIND_UP,
            x: slider_node.min_x + sld_w * 0.75,
            y: sld_cy,
            pointer_id: 0,
            timestamp_seconds: 2.032,
        },
    ];
    let mut res6: *mut NuxPlayerStepResult = ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_player_step(
                player,
                &NuxPlayerStep {
                    elapsed_seconds: 0.016,
                    pointers: slide_pointers.as_ptr(),
                    pointer_count: slide_pointers.len(),
                    ..NuxPlayerStep::default()
                },
                &mut res6,
            )
        },
        NuxStatus::Ok
    );
    let mut slide_info = NuxPlayerStepInfo::default();
    assert_eq!(
        unsafe { nux_player_step_result_info(res6, &mut slide_info) },
        NuxStatus::Ok
    );
    assert!(
        (0..slide_info.press_count).any(|i| {
            let mut p = NuxPlayerPress {
                struct_size: u32::try_from(std::mem::size_of::<NuxPlayerPress>()).unwrap(),
                kind: 0,
                object: nux_capi::NuxSceneCommandObject::default(),
                has_text: false,
                text: NuxStringView::default(),
                path: ptr::null(),
                path_len: 0,
                row_keys: ptr::null(),
                row_key_count: 0,
                value: 0.0,
            };
            let st = unsafe { nux_player_step_result_press(res6, i, &mut p) };
            st == NuxStatus::Ok && p.kind == NUX_PLAYER_PRESS_SLIDE
        }),
        "expected NUX_PLAYER_PRESS_SLIDE in step result presses"
    );
    assert!(
        seen.borrow().is_empty(),
        "Slide must NOT be forwarded through NuxPlayerDriver, saw {:?}",
        *seen.borrow()
    );
    assert_eq!(unsafe { nux_player_step_result_free(res6) }, NuxStatus::Ok);

    // Clean teardown: free player (releases SpyDriver via Box::from_raw and inner machine driver) before session.
    assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
    assert_eq!(unsafe { nux_machine_session_free(session) }, NUX_MACHINE_OK);
    assert_eq!(unsafe { nux_artboard_instance_free(inst) }, NuxStatus::Ok);
    assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
}

/// P0 #1 + P2 #8 end-to-end C-API driver test: verifies that dragging a snapped
/// `<scroll snap="item" index=idx change=set_idx>` through `nux_player_step`
/// forwards `EnginePlayerEvent::ScrollSnap` via `NuxPlayerDriver` (`event_core_type = 521`,
/// `name = "change"`, `"index"` property) into `nux_machine_scene_driver` in the
/// same frame with zero C-ABI struct changes, and that rejecting a snap in `change=`
/// emits a `PROP_SCROLL_TARGET_INDEX` write-back springing the scroller back.
#[test]
fn snapped_scroll_change_and_rejection_bridge_through_player_driver() {
    use nux_capi::{
        NUX_PLAYER_POINTER_KIND_DOWN, NUX_PLAYER_POINTER_KIND_MOVE, NUX_PLAYER_POINTER_KIND_UP,
        NuxArtboardInstance, NuxFile, NuxPlayer, NuxPlayerDriver, NuxPlayerDriverReport,
        NuxPlayerDriverRound, NuxPlayerEventPropertyView, NuxPlayerPointerEvent, NuxPlayerPress,
        NuxPlayerSchedulingInfo, NuxPlayerStep, NuxPlayerStepInfo, NuxPlayerStepResult,
        NuxRenderCallbacks, NuxSceneObject, NuxSceneWriter, NuxSemanticNodeView,
        NuxSemanticSnapshot, NuxSemanticSnapshotInfo, NuxStatus, NuxStringView,
        nux_artboard_instance_free, nux_artboard_instance_new, nux_file_free, nux_file_new_empty,
        nux_player_acknowledge_presented, nux_player_driver_set, nux_player_enable_semantics,
        nux_player_free, nux_player_new_default, nux_player_semantic_snapshot, nux_player_step,
        nux_player_step_result_free, nux_player_step_result_info, nux_player_step_result_press,
        nux_player_step_result_scheduling, nux_scene_writer_apply_commands, nux_scene_writer_mount_row,
        nux_scene_writer_mount_row_from, nux_scene_writer_move_row, nux_scene_writer_remove_row,
        nux_scene_writer_reset, nux_scene_writer_set_bool, nux_scene_writer_set_color,
        nux_scene_writer_set_number, nux_scene_writer_set_row_input_number,
        nux_scene_writer_set_text, nux_scene_writer_set_unsigned, nux_semantic_snapshot_free,
        nux_semantic_snapshot_info, nux_semantic_snapshot_node,
    };
    use nux_machine_capi::{
        NUX_MACHINE_OK, NuxMachinePlayerDriver, NuxMachineSceneWriterCalls, NuxMachineSession,
        NuxMachineStr, nux_machine_presented, nux_machine_presented_count,
        nux_machine_scene_driver, nux_machine_scene_press, nux_machine_session_free,
        nux_machine_session_open, nux_machine_start,
    };
    use primer_compile::Header;
    use primer_folder::{Compiled, Folder};
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::ptr;
    use std::rc::Rc;

    const SOURCE: &str = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state idx = 0
  state calls = 0
  state locked = false

  action set_idx(next: number)
    calls = calls + 1
    if not locked
      idx = next

  action lock_picker
    locked = true

  view
    column height=\"100%\"
      scroll id=\"wheel\" axis=\"y\" snap=\"item\" snap-align=\"center\" index=idx change=set_idx height=166
        column padding=\"67 0\"
          box height=32
            text \"Row 0\"
          box height=32
            text \"Row 1\"
          box height=32
            text \"Row 2\"
          box height=32
            text \"Row 3\"
          box height=32
            text \"Row 4\"
          box height=32
            text \"Row 5\"
          box height=32
            text \"Row 6\"
          box height=32
            text \"Row 7\"
      text `idx=${idx} calls=${calls}` id=\"status\"
      button id=\"lock_btn\" height=44 press=lock_picker
        text \"Lock\"
";

    let files = [("main.pr", SOURCE)];
    let header = Header {
        app: "nuxie.test",
        experience: "capi-scroll-snap-bridge",
        version: 1,
    };
    let built = match primer_folder::compile(&Folder {
        root: "main",
        header,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("primer compile refused:\n{}", refused.text(&files)),
    };

    let mut session: *mut NuxMachineSession = ptr::null_mut();
    let mut plan_name = 0u64;
    let mut err_buf = vec![0u8; 4096];
    let mut err_len = 0usize;
    assert_eq!(
        unsafe {
            nux_machine_session_open(
                built.plan.as_ptr(),
                built.plan.len(),
                &mut session,
                &mut plan_name,
                err_buf.as_mut_ptr(),
                err_buf.len(),
                &mut err_len,
            )
        },
        NUX_MACHINE_OK,
        "session open failed: {}",
        String::from_utf8_lossy(&err_buf[..err_len])
    );

    let mut declined = NuxMachineStr {
        ptr: ptr::null(),
        len: 0,
    };
    let start_ev = b"started";
    assert_eq!(
        unsafe {
            nux_machine_start(
                session,
                NuxMachineStr {
                    ptr: start_ev.as_ptr(),
                    len: start_ev.len(),
                },
                1_000,
                &mut declined,
            )
        },
        NUX_MACHINE_OK
    );

    let mut presented_count = 0usize;
    assert_eq!(
        unsafe { nux_machine_presented_count(session, &mut presented_count) },
        NUX_MACHINE_OK
    );
    assert_eq!(presented_count, 1);
    let (mut journey, mut instance, mut presentation) = (0u64, 0u64, 0u32);
    let mut route = NuxMachineStr {
        ptr: ptr::null(),
        len: 0,
    };
    assert_eq!(
        unsafe {
            nux_machine_presented(
                session,
                0,
                &mut journey,
                &mut instance,
                &mut route,
                &mut presentation,
            )
        },
        NUX_MACHINE_OK
    );

    let writer_calls = unsafe {
        NuxMachineSceneWriterCalls {
            set_number: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    u16,
                    f32,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_set_number)),
            set_unsigned: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    u16,
                    u32,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_set_unsigned)),
            set_bool: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    u16,
                    bool,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_set_bool)),
            set_color: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    u16,
                    u32,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_set_color)),
            set_text: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    u16,
                    NuxStringView,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_set_text)),
            reset: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_reset)),
            mount_row: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    nux_capi::NuxByteView,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_mount_row)),
            remove_row: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    nux_capi::NuxByteView,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_remove_row)),
            move_row: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    nux_capi::NuxByteView,
                    usize,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_move_row)),
            mount_row_from: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    nux_capi::NuxByteView,
                    u32,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_mount_row_from)),
            set_row_input_number: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    nux_capi::NuxByteView,
                    NuxStringView,
                    f32,
                    *mut bool,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_set_row_input_number)),
            apply_commands: Some(std::mem::transmute::<
                unsafe extern "C" fn(
                    *mut NuxSceneWriter,
                    *const NuxSceneObject,
                    *const u8,
                    usize,
                    *mut nux_capi::NuxSceneCommandOutcome,
                ) -> NuxStatus,
                _,
            >(nux_scene_writer_apply_commands)),
        }
    };

    let mut machine_driver = NuxMachinePlayerDriver {
        struct_size: 0,
        context: ptr::null_mut(),
        drive: None,
        release: None,
    };
    assert_eq!(
        unsafe {
            nux_machine_scene_driver(
                session,
                journey,
                instance,
                &writer_calls,
                &mut machine_driver,
            )
        },
        NUX_MACHINE_OK
    );

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct SeenSnap {
        core_type: u32,
        name: String,
        created_id: u64,
        index_prop: Option<u32>,
    }

    struct SpyDriver {
        inner: NuxMachinePlayerDriver,
        seen: Rc<RefCell<Vec<SeenSnap>>>,
    }

    unsafe extern "C" fn spy_drive(
        ctx: *mut c_void,
        round: *const NuxPlayerDriverRound,
        writer: *mut NuxSceneWriter,
    ) -> NuxStatus {
        let spy = unsafe { &*ctx.cast::<SpyDriver>() };
        let r = unsafe { &*round };
        {
            let mut seen = spy.seen.borrow_mut();
            for i in 0..r.report_count {
                let rep = unsafe {
                    &*r.reports
                        .cast::<u8>()
                        .add(i * r.report_stride)
                        .cast::<NuxPlayerDriverReport>()
                };
                if rep.event_core_type != 521 {
                    continue;
                }
                let name = if rep.name.data.is_null() {
                    String::new()
                } else {
                    let bytes = unsafe {
                        std::slice::from_raw_parts(rep.name.data.cast::<u8>(), rep.name.len)
                    };
                    String::from_utf8(bytes.to_vec()).expect("utf8 name")
                };
                let mut index_prop = None;
                if rep.property_count > 0 && !rep.properties.is_null() {
                    let prop = unsafe {
                        &*rep
                            .properties
                            .cast::<u8>()
                            .cast::<NuxPlayerEventPropertyView>()
                    };
                    index_prop = Some(prop.integer_value as u32);
                }
                seen.push(SeenSnap {
                    core_type: rep.event_core_type,
                    name,
                    created_id: rep.created_target_id,
                    index_prop,
                });
            }
        }
        let drive_fn = spy.inner.drive.expect("drive fn");
        let code = unsafe { drive_fn(spy.inner.context, round.cast(), writer.cast()) };
        if code == 0 {
            NuxStatus::Ok
        } else {
            NuxStatus::RuntimeError
        }
    }

    unsafe extern "C" fn spy_release(ctx: *mut c_void) {
        let spy = unsafe { Box::from_raw(ctx.cast::<SpyDriver>()) };
        if let Some(release_fn) = spy.inner.release {
            unsafe { release_fn(spy.inner.context) };
        }
    }

    let seen = Rc::new(RefCell::new(Vec::<SeenSnap>::new()));
    let spy_ptr = Box::into_raw(Box::new(SpyDriver {
        inner: machine_driver,
        seen: Rc::clone(&seen),
    }));

    let callbacks = NuxRenderCallbacks::default();
    let mut file: *mut NuxFile = ptr::null_mut();
    assert_eq!(
        unsafe { nux_file_new_empty(390.0, 844.0, &callbacks, &mut file) },
        NuxStatus::Ok
    );
    let mut inst: *mut NuxArtboardInstance = ptr::null_mut();
    assert_eq!(
        unsafe { nux_artboard_instance_new(file, 0, &mut inst) },
        NuxStatus::Ok
    );
    let mut player: *mut NuxPlayer = ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_default(inst, &mut player) },
        NuxStatus::Ok
    );
    assert_eq!(
        unsafe { nux_player_enable_semantics(player) },
        NuxStatus::Ok
    );
    let driver_table = NuxPlayerDriver {
        struct_size: u32::try_from(std::mem::size_of::<NuxPlayerDriver>()).unwrap(),
        context: spy_ptr.cast(),
        drive: Some(spy_drive),
        release: Some(spy_release),
    };
    assert_eq!(
        unsafe { nux_player_driver_set(player, &driver_table) },
        NuxStatus::Ok
    );

    let read_semantic_nodes = |player: *mut NuxPlayer, res: *const NuxPlayerStepResult| -> Vec<(String, f32, f32, f32, f32)> {
        let mut sched = NuxPlayerSchedulingInfo::default();
        assert_eq!(
            unsafe { nux_player_step_result_scheduling(res, &mut sched) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { nux_player_acknowledge_presented(player, sched.render_revision) },
            NuxStatus::Ok
        );
        let mut snap: *mut NuxSemanticSnapshot = ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_semantic_snapshot(player, &mut snap) },
            NuxStatus::Ok
        );
        let mut info = NuxSemanticSnapshotInfo {
            struct_size: u32::try_from(std::mem::size_of::<NuxSemanticSnapshotInfo>()).unwrap(),
            render_revision: 0,
            tree_version: 0,
            node_count: 0,
            scroll_region_count: 0,
        };
        assert_eq!(
            unsafe { nux_semantic_snapshot_info(snap, &mut info) },
            NuxStatus::Ok
        );
        let mut out = Vec::new();
        for i in 0..info.node_count {
            let mut node = NuxSemanticNodeView::default();
            node.struct_size =
                u32::try_from(std::mem::size_of::<NuxSemanticNodeView>()).unwrap();
            assert_eq!(
                unsafe { nux_semantic_snapshot_node(snap, i, &mut node) },
                NuxStatus::Ok
            );
            if !node.label.data.is_null() && node.label.len > 0 {
                let bytes = unsafe {
                    std::slice::from_raw_parts(node.label.data.cast::<u8>(), node.label.len)
                };
                if let Ok(s) = std::str::from_utf8(bytes) {
                    out.push((s.to_owned(), node.min_x, node.min_y, node.max_x, node.max_y));
                }
            }
        }
        assert_eq!(unsafe { nux_semantic_snapshot_free(snap) }, NuxStatus::Ok);
        out
    };

    // Initial mount step.
    let mut res0: *mut NuxPlayerStepResult = ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_step(player, &NuxPlayerStep::default(), &mut res0) },
        NuxStatus::Ok
    );
    let nodes0 = read_semantic_nodes(player, res0);
    assert!(
        nodes0.iter().any(|(l, ..)| l == "idx=0 calls=0"),
        "expected initial status idx=0 calls=0, got {nodes0:?}"
    );
    let lock_rect = nodes0
        .iter()
        .find(|(l, ..)| l == "Lock")
        .map(|(_, x0, y0, x1, y1)| (*x0, *y0, *x1, *y1))
        .expect("Lock button semantic node");
    assert_eq!(unsafe { nux_player_step_result_free(res0) }, NuxStatus::Ok);

    // Drag up inside the 166pt wheel (y: 130 -> 34, delta = -96pt = 3 rows) and release slowly.
    let mut t = 0.016_f32;
    let step_ptr = |player: *mut NuxPlayer, kind: u32, y: f32, ts: f32| -> *mut NuxPlayerStepResult {
        let ev = NuxPlayerPointerEvent {
            kind,
            x: 195.0,
            y,
            pointer_id: 0,
            timestamp_seconds: ts,
        };
        let mut res: *mut NuxPlayerStepResult = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_player_step(
                    player,
                    &NuxPlayerStep {
                        elapsed_seconds: 0.016,
                        pointers: &ev,
                        pointer_count: 1,
                        ..NuxPlayerStep::default()
                    },
                    &mut res,
                )
            },
            NuxStatus::Ok
        );
        res
    };

    let r = step_ptr(player, NUX_PLAYER_POINTER_KIND_DOWN, 130.0, t);
    assert_eq!(unsafe { nux_player_step_result_free(r) }, NuxStatus::Ok);
    for i in 1..=10 {
        t += 0.016;
        let y = 130.0 - (i as f32) * 9.6;
        let r = step_ptr(player, NUX_PLAYER_POINTER_KIND_MOVE, y, t);
        assert_eq!(unsafe { nux_player_step_result_free(r) }, NuxStatus::Ok);
    }
    // Hold still to zero velocity before lift.
    for _ in 0..8 {
        t += 0.016;
        let r = step_ptr(player, NUX_PLAYER_POINTER_KIND_MOVE, 34.0, t);
        assert_eq!(unsafe { nux_player_step_result_free(r) }, NuxStatus::Ok);
    }
    t += 0.016;
    let res_up = step_ptr(player, NUX_PLAYER_POINTER_KIND_UP, 34.0, t);

    // Same-frame delivery: NuxPlayerDriver MUST have forwarded core_type 521 ("change")
    // and updated Primer state immediately inside `res_up`!
    let snaps = seen.borrow().clone();
    assert_eq!(
        snaps.len(),
        1,
        "expected exactly 1 ScrollSnap report forwarded through NuxPlayerDriver, got {snaps:?}"
    );
    assert_eq!(snaps[0].core_type, 521);
    assert_eq!(snaps[0].name, "change");
    assert!(snaps[0].created_id > 0);
    let committed_idx = snaps[0].index_prop.expect("index property");
    assert!(
        (2..=4).contains(&committed_idx),
        "expected snapped index near row 3, got {committed_idx}"
    );
    let nodes_after = read_semantic_nodes(player, res_up);
    assert!(
        nodes_after
            .iter()
            .any(|(l, ..)| l == &format!("idx={committed_idx} calls=1")),
        "expected same-frame Primer state update to idx={committed_idx} calls=1, got {nodes_after:?}"
    );
    assert_eq!(unsafe { nux_player_step_result_free(res_up) }, NuxStatus::Ok);

    // Settle spring frames and verify zero spurious feedback echoes!
    for _ in 0..40 {
        let mut r: *mut NuxPlayerStepResult = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_player_step(
                    player,
                    &NuxPlayerStep {
                        elapsed_seconds: 0.016,
                        ..NuxPlayerStep::default()
                    },
                    &mut r,
                )
            },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_player_step_result_free(r) }, NuxStatus::Ok);
    }
    assert_eq!(
        seen.borrow().len(),
        1,
        "settling spring must not echo additional ScrollSnap reports"
    );

    // Tap "Lock" button so `set_idx` rejects subsequent snaps, then drag the wheel again.
    // The driver MUST invoke `set_idx` (`calls=2`, `idx` unchanged) AND write back
    // `PROP_SCROLL_TARGET_INDEX = committed_idx` so the wheel springs back cleanly!
    let lx = (lock_rect.0 + lock_rect.2) * 0.5;
    let ly = (lock_rect.1 + lock_rect.3) * 0.5;
    t += 0.016;
    let tap_evs = [
        NuxPlayerPointerEvent {
            kind: NUX_PLAYER_POINTER_KIND_DOWN,
            x: lx,
            y: ly,
            pointer_id: 0,
            timestamp_seconds: t,
        },
        NuxPlayerPointerEvent {
            kind: NUX_PLAYER_POINTER_KIND_UP,
            x: lx,
            y: ly,
            pointer_id: 0,
            timestamp_seconds: t + 0.016,
        },
    ];
    let mut res_tap: *mut NuxPlayerStepResult = ptr::null_mut();
    assert_eq!(
        unsafe {
            nux_player_step(
                player,
                &NuxPlayerStep {
                    elapsed_seconds: 0.016,
                    pointers: tap_evs.as_ptr(),
                    pointer_count: tap_evs.len(),
                    ..NuxPlayerStep::default()
                },
                &mut res_tap,
            )
        },
        NuxStatus::Ok
    );
    let mut tap_info = NuxPlayerStepInfo::default();
    assert_eq!(
        unsafe { nux_player_step_result_info(res_tap, &mut tap_info) },
        NuxStatus::Ok
    );
    let mut lock_created_id = 0u64;
    for i in 0..tap_info.press_count {
        let mut p = NuxPlayerPress {
            struct_size: u32::try_from(std::mem::size_of::<NuxPlayerPress>()).unwrap(),
            kind: 0,
            object: nux_capi::NuxSceneCommandObject::default(),
            has_text: false,
            text: NuxStringView::default(),
            path: ptr::null(),
            path_len: 0,
            row_keys: ptr::null(),
            row_key_count: 0,
            value: 0.0,
        };
        if unsafe { nux_player_step_result_press(res_tap, i, &mut p) } == NuxStatus::Ok {
            lock_created_id = p.object.value;
            break;
        }
    }
    assert_eq!(unsafe { nux_player_step_result_free(res_tap) }, NuxStatus::Ok);
    assert!(lock_created_id > 0, "expected Lock button tap press");
    let lock_obj = NuxSceneObject {
        struct_size: u32::try_from(std::mem::size_of::<NuxSceneObject>()).unwrap(),
        local_id: 0,
        path: ptr::null(),
        path_len: 0,
        row_keys: ptr::null(),
        row_key_count: 0,
        created_id: lock_created_id,
        object_kind: 2,
    };
    assert_eq!(
        unsafe {
            nux_machine_scene_press(
                session,
                journey,
                instance,
                (&raw const lock_obj).cast(),
                2_000,
            )
        },
        NUX_MACHINE_OK
    );

    // Drag up another 3 rows while locked -> `set_idx` rejects (keeps `idx == committed_idx`, `calls=2`).
    t += 0.032;
    let r = step_ptr(player, NUX_PLAYER_POINTER_KIND_DOWN, 130.0, t);
    assert_eq!(unsafe { nux_player_step_result_free(r) }, NuxStatus::Ok);
    for i in 1..=10 {
        t += 0.016;
        let y = 130.0 - (i as f32) * 9.6;
        let r = step_ptr(player, NUX_PLAYER_POINTER_KIND_MOVE, y, t);
        assert_eq!(unsafe { nux_player_step_result_free(r) }, NuxStatus::Ok);
    }
    for _ in 0..8 {
        t += 0.016;
        let r = step_ptr(player, NUX_PLAYER_POINTER_KIND_MOVE, 34.0, t);
        assert_eq!(unsafe { nux_player_step_result_free(r) }, NuxStatus::Ok);
    }
    t += 0.016;
    let res_reject = step_ptr(player, NUX_PLAYER_POINTER_KIND_UP, 34.0, t);
    let nodes_reject = read_semantic_nodes(player, res_reject);
    assert!(
        nodes_reject
            .iter()
            .any(|(l, ..)| l == &format!("idx={committed_idx} calls=2")),
        "expected rejected snap to keep idx={committed_idx} with calls=2, got {nodes_reject:?}"
    );
    assert_eq!(unsafe { nux_player_step_result_free(res_reject) }, NuxStatus::Ok);

    // Settle the write-back animation and verify no spurious feedback snap fires!
    let snaps_before_settle = seen.borrow().len();
    for _ in 0..40 {
        let mut r: *mut NuxPlayerStepResult = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_player_step(
                    player,
                    &NuxPlayerStep {
                        elapsed_seconds: 0.016,
                        ..NuxPlayerStep::default()
                    },
                    &mut r,
                )
            },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_player_step_result_free(r) }, NuxStatus::Ok);
    }
    assert_eq!(
        seen.borrow().len(),
        snaps_before_settle,
        "write-back settle must not echo another ScrollSnap report"
    );

    assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
    assert_eq!(unsafe { nux_machine_session_free(session) }, NUX_MACHINE_OK);
    assert_eq!(unsafe { nux_artboard_instance_free(inst) }, NuxStatus::Ok);
    assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
}

#[test]
fn c_api_audio_mixer_validates_arguments_and_planar_overlap_safely() {
    use nux_capi::*;
    use std::ptr;

    assert_eq!(unsafe { nux_player_audio_processor_active_count(ptr::null()) }, 0);
    assert_eq!(unsafe { nux_audio_mixer_active_count(ptr::null()) }, 0);
    assert_eq!(unsafe { nux_audio_mixer_retain(ptr::null()) }, NuxStatus::NullArgument);
    assert_eq!(unsafe { nux_audio_mixer_release(ptr::null()) }, NuxStatus::Ok);

    let mut mixer: *const NuxAudioMixer = ptr::dangling();
    assert_eq!(
        unsafe { nux_player_audio_processor_mixer_retain(ptr::null(), &mut mixer) },
        NuxStatus::NullArgument
    );
    assert!(mixer.is_null());

    let file = new_empty_file();
    let mut artboard: *mut NuxArtboardInstance = ptr::null_mut();
    assert_eq!(
        unsafe { nux_artboard_instance_new(file, 0, &mut artboard) },
        NuxStatus::Ok
    );
    let mut player: *mut NuxPlayer = ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_static(artboard, &mut player) },
        NuxStatus::Ok
    );

    assert_eq!(
        unsafe { nux_player_audio_processor_configure(player, 0, 2, 128) },
        NuxStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { nux_player_audio_processor_configure(player, 48_000, 9, 128) },
        NuxStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { nux_player_audio_processor_set_offline(player, true, 48_000, 0, 128) },
        NuxStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { nux_player_audio_processor_set_offline(player, false, 0, 0, 0) },
        NuxStatus::Ok
    );

    // Overlapping planar buffers must be rejected cleanly with 0 frames written.
    let mut shared = vec![0.5f32; 64];
    let overlap_ptrs: [*mut f32; 2] = [shared.as_mut_ptr(), unsafe { shared.as_mut_ptr().add(16) }];
    assert_eq!(
        unsafe {
            nux_player_audio_processor_render_planar(
                player,
                overlap_ptrs.as_ptr(),
                2,
                32,
                48_000,
            )
        },
        0
    );

    assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
    assert_eq!(unsafe { nux_artboard_instance_free(artboard) }, NuxStatus::Ok);
    assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
}

#[cfg(feature = "scripting")]
#[test]
fn c_api_audio_processor_renders_interleaved_planar_offline_and_concurrently_on_audio_thread() {
    use nux::engine::{
        NxcbBuilder, ObjectRef,
        scene::TYPE_LAYOUT_COMPONENT,
        script::{PROP_SCRIPTED_DRAWABLE_ASSET_ID, TYPE_SCRIPTED_DRAWABLE},
    };
    use nux_capi::*;
    use std::ptr;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    fn compile_enveloped(source: &str) -> Vec<u8> {
        use nux_luau_compiler::functions::luau_compile::luau_compile;
        nux_luau_common::set_all_flags(true);
        let mut output_size = 0usize;
        let output = luau_compile(
            source.as_ptr().cast(),
            source.len(),
            ptr::null_mut(),
            &mut output_size,
        );
        assert!(!output.is_null(), "compile test luau");
        let bytes = unsafe { std::slice::from_raw_parts(output.cast::<u8>(), output_size) };
        let mut enveloped = Vec::with_capacity(1 + bytes.len());
        enveloped.push(0u8);
        enveloped.extend_from_slice(bytes);
        enveloped
    }

    let bowl_proc = compile_enveloped(
        r#"
        return {
            init = function(self, sr, _maxFrames, ch, input)
                self.sr, self.ch, self.phase = sr, ch, 0
                self.freq = (input and input.freq) or 440
            end,
            process = function(self, out, frames)
                local step = (2 * math.pi * self.freq) / self.sr
                for i = 0, frames - 1 do
                    local s = math.sin(self.phase) * 0.5
                    self.phase = self.phase + step
                    for c = 0, self.ch - 1 do
                        buffer.writef32(out, (i * self.ch + c) * 4, s)
                    end
                end
            end,
        }
        "#,
    );
    let canvas_host = compile_enveloped(
        r#"
        return function()
            return {
                init = function(self)
                    self.bowl = Audio.start("audio/bowl.luau", { freq = 440 })
                    return true
                end,
                draw = function(self, _r) end,
            }
        end
        "#,
    );

    let run_offline_capture = || -> Vec<f32> {
        let file = new_empty_file();
        let proc_name = "audio/bowl.luau";
        let host_name = "scripts/host.luau";
        assert_eq!(
            unsafe {
                nux_file_register_script(
                    file,
                    NuxStringView {
                        data: proc_name.as_ptr().cast(),
                        len: proc_name.len(),
                    },
                    bowl_proc.as_ptr(),
                    bowl_proc.len(),
                )
            },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe {
                nux_file_register_script(
                    file,
                    NuxStringView {
                        data: host_name.as_ptr().cast(),
                        len: host_name.len(),
                    },
                    canvas_host.as_ptr(),
                    canvas_host.len(),
                )
            },
            NuxStatus::Ok
        );
        let mut artboard: *mut NuxArtboardInstance = ptr::null_mut();
        assert_eq!(
            unsafe { nux_artboard_instance_new(file, 0, &mut artboard) },
            NuxStatus::Ok
        );
        let mut player: *mut NuxPlayer = ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_new_static(artboard, &mut player) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { nux_player_audio_processor_set_offline(player, true, 48_000, 2, 128) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { nux_player_audio_processor_set_offline_frame(player, 0) },
            NuxStatus::Ok
        );

        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
            .set_asset(ObjectRef::Id(2), PROP_SCRIPTED_DRAWABLE_ASSET_ID, host_name);
        let nxcb = b.finish();
        struct MountOnce {
            nxcb: Vec<u8>,
            done: bool,
        }
        unsafe extern "C" fn drive_fn(
            ctx: *mut std::ffi::c_void,
            _round: *const NuxPlayerDriverRound,
            writer: *mut NuxSceneWriter,
        ) -> NuxStatus {
            let state = unsafe { &mut *ctx.cast::<MountOnce>() };
            if !state.done {
                state.done = true;
                let target = NuxSceneObject {
                    struct_size: u32::try_from(std::mem::size_of::<NuxSceneObject>()).unwrap(),
                    local_id: 0,
                    path: ptr::null(),
                    path_len: 0,
                    row_keys: ptr::null(),
                    row_key_count: 0,
                    created_id: 0,
                    object_kind: NUX_SCENE_COMMAND_OBJECT_LOADED,
                };
                let mut outcome = NuxSceneCommandOutcome {
                    struct_size: u32::try_from(std::mem::size_of::<NuxSceneCommandOutcome>())
                        .unwrap(),
                    refusal: 0,
                    problem: 0,
                    has_command_index: false,
                    command_index: 0,
                    has_byte_offset: false,
                    byte_offset: 0,
                    reason: NuxStringView::default(),
                    revision: 0,
                    rebuilt: false,
                    created: ptr::null(),
                    created_count: 0,
                    dropped: ptr::null(),
                    dropped_count: 0,
                    moved: ptr::null(),
                    moved_count: 0,
                    played: ptr::null(),
                    played_count: 0,
                    ended: ptr::null(),
                    ended_count: 0,
                };
                let _ = unsafe {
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
        let mut mount = MountOnce { nxcb, done: false };
        let driver = NuxPlayerDriver {
            struct_size: u32::try_from(std::mem::size_of::<NuxPlayerDriver>()).unwrap(),
            context: (&raw mut mount).cast(),
            drive: Some(drive_fn),
            release: None,
        };
        assert_eq!(unsafe { nux_player_driver_set(player, &driver) }, NuxStatus::Ok);
        let mut step_res: *mut NuxPlayerStepResult = ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_step(player, &NuxPlayerStep::default(), &mut step_res) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_player_step_result_free(step_res) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_player_audio_processor_active_count(player) }, 1);

        let mut out = vec![0.0f32; 256 * 2];
        let written = unsafe {
            nux_player_audio_processor_render_interleaved(
                player,
                out.as_mut_ptr(),
                256,
                2,
                48_000,
            )
        };
        assert_eq!(written, 256);

        // Retain independent NuxAudioMixer and pull concurrently from a dedicated OS audio thread
        // while main thread steps and then frees the player!
        let mut mixer: *const NuxAudioMixer = ptr::null();
        assert_eq!(
            unsafe { nux_player_audio_processor_mixer_retain(player, &mut mixer) },
            NuxStatus::Ok
        );
        assert!(!mixer.is_null());
        assert_eq!(unsafe { nux_audio_mixer_retain(mixer) }, NuxStatus::Ok);
        let mixer_addr = mixer as usize;
        let stop_thread = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop_thread);
        let non_zero_blocks = Arc::new(AtomicUsize::new(0));
        let non_zero_clone = Arc::clone(&non_zero_blocks);
        let audio_thread = std::thread::spawn(move || {
            let m = mixer_addr as *const NuxAudioMixer;
            let mut left = vec![0.0f32; 128];
            let mut right = vec![0.0f32; 128];
            let mut iters = 0usize;
            while !stop_clone.load(Ordering::Acquire) && iters < 200 {
                let mut ptrs = [left.as_mut_ptr(), right.as_mut_ptr()];
                let n = unsafe { nux_audio_mixer_render_planar(m, ptrs.as_mut_ptr(), 2, 128, 48_000) };
                assert_eq!(n, 128);
                assert!(left.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
                assert!(right.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
                if left.iter().any(|s| s.abs() > 0.05) {
                    non_zero_clone.fetch_add(1, Ordering::Relaxed);
                }
                iters += 1;
            }
            assert_eq!(unsafe { nux_audio_mixer_release(m) }, NuxStatus::Ok);
        });

        for _ in 0..8 {
            let mut r: *mut NuxPlayerStepResult = ptr::null_mut();
            assert_eq!(
                unsafe {
                    nux_player_step(
                        player,
                        &NuxPlayerStep {
                            elapsed_seconds: 0.016,
                            ..NuxPlayerStep::default()
                        },
                        &mut r,
                    )
                },
                NuxStatus::Ok
            );
            assert_eq!(unsafe { nux_player_step_result_free(r) }, NuxStatus::Ok);
        }

        // Free player while audio thread is still pulling -> must never deadlock or UAF!
        assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_artboard_instance_free(artboard) }, NuxStatus::Ok);
        stop_thread.store(true, Ordering::Release);
        audio_thread.join().expect("audio thread join");
        assert!(
            non_zero_blocks.load(Ordering::Relaxed) > 0,
            "audio thread must have observed non-zero rendered PCM blocks"
        );

        // After player teardown, retained mixer reports 0 active lanes and emits pure silence!
        assert_eq!(unsafe { nux_audio_mixer_active_count(mixer) }, 0);
        let mut post_silence = vec![1.0f32; 128 * 2];
        assert_eq!(
            unsafe {
                nux_audio_mixer_render_interleaved(mixer, post_silence.as_mut_ptr(), 128, 2, 48_000)
            },
            128
        );
        assert!(
            post_silence.iter().all(|&s| s == 0.0),
            "retained mixer must emit exact 0.0 silence after player free"
        );
        assert_eq!(unsafe { nux_audio_mixer_release(mixer) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
        out
    };

    let first = run_offline_capture();
    let second = run_offline_capture();
    assert!(
        first.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)),
        "offline PCM must be finite and within [-1, 1]"
    );
    assert!(
        first.iter().any(|s| s.abs() > 0.1),
        "offline PCM must be non-zero"
    );
    assert_eq!(
        first, second,
        "deterministic offline PCM render must be bit-identical across runs"
    );
}

#[test]
fn c_api_audio_mixer_rejects_misaligned_pointers_and_renders_large_blocks() {
    use nux_capi::*;
    use std::ptr;

    let file = new_empty_file();
    let mut artboard: *mut NuxArtboardInstance = ptr::null_mut();
    assert_eq!(
        unsafe { nux_artboard_instance_new(file, 0, &mut artboard) },
        NuxStatus::Ok
    );
    let mut player: *mut NuxPlayer = ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_static(artboard, &mut player) },
        NuxStatus::Ok
    );

    // 1. Misaligned `out_mixer` must return InvalidArgument without UB.
    let mut raw_ptr_buf = [0u8; 32];
    let misaligned_out_mixer =
        unsafe { raw_ptr_buf.as_mut_ptr().add(1) }.cast::<*const NuxAudioMixer>();
    assert_eq!(
        unsafe { nux_player_audio_processor_mixer_retain(player, misaligned_out_mixer) },
        NuxStatus::InvalidArgument
    );

    let mut mixer: *const NuxAudioMixer = ptr::null();
    assert_eq!(
        unsafe { nux_player_audio_processor_mixer_retain(player, &mut mixer) },
        NuxStatus::Ok
    );
    assert!(!mixer.is_null());

    // 2. Misaligned `*mut f32` for interleaved render must return 0 without UB.
    let mut raw_f32_buf = [0u8; 64];
    let misaligned_f32 = unsafe { raw_f32_buf.as_mut_ptr().add(1) }.cast::<f32>();
    assert_eq!(
        unsafe { nux_audio_mixer_render_interleaved(mixer, misaligned_f32, 4, 2, 48_000) },
        0
    );
    assert_eq!(
        unsafe {
            nux_player_audio_processor_render_interleaved(player, misaligned_f32, 4, 2, 48_000)
        },
        0
    );

    // 3. Misaligned `channels_out` array pointer AND misaligned channel element pointer
    //    must both return 0 without UB.
    let misaligned_ch_array = unsafe { raw_ptr_buf.as_mut_ptr().add(1) }.cast::<*mut f32>();
    assert_eq!(
        unsafe { nux_audio_mixer_render_planar(mixer, misaligned_ch_array, 2, 4, 48_000) },
        0
    );
    let mut aligned_ch = [0.0f32; 8];
    let mut bad_ptrs = [aligned_ch.as_mut_ptr(), misaligned_f32];
    assert_eq!(
        unsafe { nux_audio_mixer_render_planar(mixer, bad_ptrs.as_mut_ptr(), 2, 4, 48_000) },
        0
    );

    // 4. Large 4096-frame interleaved & planar pulls work cleanly in chunks.
    let mut big_interleaved = vec![1.0f32; 4096 * 2];
    assert_eq!(
        unsafe {
            nux_audio_mixer_render_interleaved(mixer, big_interleaved.as_mut_ptr(), 4096, 2, 48_000)
        },
        4096
    );
    assert!(big_interleaved.iter().all(|&s| s == 0.0));
    let mut big_l = vec![1.0f32; 4096];
    let mut big_r = vec![1.0f32; 4096];
    let mut big_ptrs = [big_l.as_mut_ptr(), big_r.as_mut_ptr()];
    assert_eq!(
        unsafe { nux_audio_mixer_render_planar(mixer, big_ptrs.as_mut_ptr(), 2, 4096, 48_000) },
        4096
    );
    assert!(big_l.iter().all(|&s| s == 0.0));
    assert!(big_r.iter().all(|&s| s == 0.0));

    assert_eq!(unsafe { nux_audio_mixer_release(mixer) }, NuxStatus::Ok);
    assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
    assert_eq!(unsafe { nux_artboard_instance_free(artboard) }, NuxStatus::Ok);
    assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
}

#[test]
#[allow(clippy::panic, clippy::missing_transmute_annotations)]
fn c_api_machine_component_artboards_materialize_and_render_nested_canvas_inputs() {
    use nux_capi::*;
    use nux_machine_capi::{
        NUX_MACHINE_OK, NuxMachinePlayerDriver, NuxMachineSceneWriterCalls, NuxMachineSession,
        NuxMachineStr, nux_machine_presented, nux_machine_presented_count,
        nux_machine_scene_component_artboard, nux_machine_scene_component_artboard_count,
        nux_machine_scene_driver, nux_machine_session_free, nux_machine_session_open,
        nux_machine_start,
    };
    use std::collections::HashMap;
    use std::ptr;

    fn compile_enveloped(source: &str) -> Vec<u8> {
        let bytes = nux_luau_compiler::compile_source(
            source,
            &nux_luau_compiler::SafeCompileOptions::default(),
        )
        .expect("compile luau script");
        let mut enveloped = Vec::with_capacity(1 + bytes.len());
        enveloped.push(0u8);
        enveloped.extend_from_slice(&bytes);
        enveloped
    }

    const STAGE_SCRIPT: &str = "\
type Inputs = {
    card: Input<Component>,
}
type State = {
    card: Input<Component>,
    inst: any,
}
local function draw(self: State, renderer: Renderer)
    if self.inst == nil and self.card ~= nil then
        self.inst = self.card:instance()
    end
    if self.inst ~= nil then
        self.inst:advance(0)
        self.inst:draw(renderer)
    end
end
return function(): Node<Inputs>
    return {
        draw = draw,
    }
end
";
    const BADGE_HOLDER_SCRIPT: &str = "\
type Inputs = {
    badge: Input<Component>,
}
type State = {
    badge: Input<Component>,
    inst: any,
}
local function draw(self: State, renderer: Renderer)
    if self.inst == nil and self.badge ~= nil then
        self.inst = self.badge:instance()
    end
    if self.inst ~= nil then
        self.inst:advance(0)
        self.inst:draw(renderer)
    end
end
return function(): Node<Inputs>
    return {
        draw = draw,
    }
end
";
    const MAIN_PR: &str = "\
use canvas from \"nux/graphics\"

routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Badge
  view
    box width=60 height=30 background-color=#e11d48

component Card
  view
    box width=160 height=100 background-color=#2563eb
      canvas \"scripts/badge_holder.luau\" id=\"inner\" width=60 height=30 badge=Badge

component Home
  view
    column width=240 height=160
      canvas \"scripts/stage.luau\" id=\"stage\" width=240 height=160 card=Card
";

    let files = [
        ("main.pr", MAIN_PR),
        ("scripts/stage.luau", STAGE_SCRIPT),
        ("scripts/badge_holder.luau", BADGE_HOLDER_SCRIPT),
    ];
    let header = primer_compile::Header {
        app: "nuxie.test",
        experience: "capi-component-artboards",
        version: 1,
    };
    let built = match primer_folder::compile(&primer_folder::Folder {
        root: "main",
        header,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        primer_folder::Compiled::Built(built) => built,
        primer_folder::Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };

    let stage_bytecode = compile_enveloped(STAGE_SCRIPT);
    let badge_holder_bytecode = compile_enveloped(BADGE_HOLDER_SCRIPT);

    #[derive(Default)]
    struct DrawCapture {
        next_handle: u64,
        paint_colors: HashMap<u64, u32>,
        drawn_colors: Vec<u32>,
    }

    unsafe extern "C" fn cap_make_path(
        user_data: *mut c_void,
        _path: *const NuxRawPathView,
        _fill_rule: u8,
    ) -> u64 {
        let cap = unsafe { &mut *user_data.cast::<DrawCapture>() };
        cap.next_handle += 1;
        cap.next_handle
    }

    unsafe extern "C" fn cap_make_handle(user_data: *mut c_void) -> u64 {
        let cap = unsafe { &mut *user_data.cast::<DrawCapture>() };
        cap.next_handle += 1;
        cap.next_handle
    }

    unsafe extern "C" fn cap_paint_color(user_data: *mut c_void, paint: u64, color: u32) {
        let cap = unsafe { &mut *user_data.cast::<DrawCapture>() };
        cap.paint_colors.insert(paint, color);
    }

    unsafe extern "C" fn cap_draw_path(user_data: *mut c_void, _path: u64, paint: u64) {
        let cap = unsafe { &mut *user_data.cast::<DrawCapture>() };
        if let Some(&color) = cap.paint_colors.get(&paint) {
            cap.drawn_colors.push(color);
        }
    }

    struct OneShotBatch<'a> {
        bytes: &'a [u8],
        applied: bool,
    }

    unsafe extern "C" fn one_shot_drive(
        context: *mut c_void,
        round: *const NuxPlayerDriverRound,
        writer: *mut NuxSceneWriter,
    ) -> NuxStatus {
        let state = unsafe { &mut *context.cast::<OneShotBatch<'_>>() };
        if unsafe { (*round).index } != 0 || state.applied || state.bytes.is_empty() {
            return NuxStatus::Ok;
        }
        state.applied = true;
        let mut root: NuxSceneObject = unsafe { std::mem::zeroed() };
        root.struct_size = std::mem::size_of::<NuxSceneObject>() as u32;
        root.object_kind = NUX_SCENE_COMMAND_OBJECT_LOADED;
        root.local_id = 0;
        let mut outcome: NuxSceneCommandOutcome = unsafe { std::mem::zeroed() };
        outcome.struct_size = std::mem::size_of::<NuxSceneCommandOutcome>() as u32;
        unsafe {
            nux_scene_writer_apply_commands(
                writer,
                &root,
                state.bytes.as_ptr(),
                state.bytes.len(),
                &mut outcome,
            )
        }
    }

    let run_with_component_artboards = |register_components: bool| -> Vec<u32> {
        // Open NuxMachineSession and start the Experience.
        let mut session: *mut NuxMachineSession = ptr::null_mut();
        let mut plan_name = 0u64;
        let mut refusals = vec![0u8; 4096];
        let mut refusals_len = 0usize;
        assert_eq!(
            unsafe {
                nux_machine_session_open(
                    built.plan.as_ptr(),
                    built.plan.len(),
                    &mut session,
                    &mut plan_name,
                    refusals.as_mut_ptr(),
                    refusals.len(),
                    &mut refusals_len,
                )
            },
            NUX_MACHINE_OK
        );
        let ev = "started";
        let mut declined = NuxMachineStr { ptr: ptr::null(), len: 0 };
        assert_eq!(
            unsafe {
                nux_machine_start(
                    session,
                    NuxMachineStr { ptr: ev.as_ptr(), len: ev.len() },
                    100,
                    &mut declined,
                )
            },
            NUX_MACHINE_OK
        );
        let mut presented_count = 0usize;
        assert_eq!(
            unsafe { nux_machine_presented_count(session, &mut presented_count) },
            NUX_MACHINE_OK
        );
        assert_eq!(presented_count, 1);
        let (mut journey, mut instance, mut presentation) = (0u64, 0u64, 0u32);
        let mut route_name = NuxMachineStr { ptr: ptr::null(), len: 0 };
        assert_eq!(
            unsafe {
                nux_machine_presented(
                    session,
                    0,
                    &mut journey,
                    &mut instance,
                    &mut route_name,
                    &mut presentation,
                )
            },
            NUX_MACHINE_OK
        );

        let mut capture = DrawCapture::default();
        let callbacks = NuxRenderCallbacks {
            user_data: (&mut capture as *mut DrawCapture).cast::<c_void>(),
            make_render_path: Some(cap_make_path),
            make_empty_render_path: Some(cap_make_handle),
            make_render_paint: Some(cap_make_handle),
            render_paint_color: Some(cap_paint_color),
            draw_path: Some(cap_draw_path),
            ..NuxRenderCallbacks::default()
        };
        let mut file: *mut NuxFile = ptr::null_mut();
        assert_eq!(
            unsafe { nux_file_new_empty(240.0, 160.0, &callbacks, &mut file) },
            NuxStatus::Ok
        );

        for (script_name, bytecode) in [
            ("scripts/stage.luau", stage_bytecode.as_slice()),
            ("scripts/badge_holder.luau", badge_holder_bytecode.as_slice()),
        ] {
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
        }

        if register_components {
            let mut comp_count = 0usize;
            assert_eq!(
                unsafe { nux_machine_scene_component_artboard_count(session, &mut comp_count) },
                NUX_MACHINE_OK
            );
            assert_eq!(comp_count, 2);

            let tmpl_name = "nux:component:template";
            let mut tmpl_idx = 0usize;
            assert_eq!(
                unsafe {
                    nux_file_register_empty_artboard(
                        file,
                        NuxStringView {
                            data: tmpl_name.as_ptr().cast(),
                            len: tmpl_name.len(),
                        },
                        240.0,
                        160.0,
                        &mut tmpl_idx,
                    )
                },
                NuxStatus::Ok
            );

            for i in 0..comp_count {
                let mut name = NuxMachineStr { ptr: ptr::null(), len: 0 };
                let (mut w, mut h) = (0.0f32, 0.0f32);
                let mut nxcb_ptr: *const u8 = ptr::null();
                let mut nxcb_len = 0usize;
                assert_eq!(
                    unsafe {
                        nux_machine_scene_component_artboard(
                            session,
                            i,
                            240.0,
                            160.0,
                            &mut name,
                            &mut w,
                            &mut h,
                            &mut nxcb_ptr,
                            &mut nxcb_len,
                        )
                    },
                    NUX_MACHINE_OK
                );
                let name_owned = unsafe {
                    std::str::from_utf8(std::slice::from_raw_parts(name.ptr, name.len))
                        .unwrap()
                        .to_owned()
                };
                let nxcb_owned =
                    unsafe { std::slice::from_raw_parts(nxcb_ptr, nxcb_len).to_vec() };

                let mut target_idx = 0usize;
                assert_eq!(
                    unsafe {
                        nux_file_register_empty_artboard(
                            file,
                            NuxStringView {
                                data: name_owned.as_ptr().cast(),
                                len: name_owned.len(),
                            },
                            w,
                            h,
                            &mut target_idx,
                        )
                    },
                    NuxStatus::Ok
                );

                let mut tmpl_ab: *mut NuxArtboardInstance = ptr::null_mut();
                assert_eq!(
                    unsafe { nux_artboard_instance_new(file, tmpl_idx, &mut tmpl_ab) },
                    NuxStatus::Ok
                );
                let mut tmpl_player: *mut NuxPlayer = ptr::null_mut();
                assert_eq!(
                    unsafe { nux_player_new_static(tmpl_ab, &mut tmpl_player) },
                    NuxStatus::Ok
                );
                assert_eq!(
                    unsafe { nux_player_layout_size_set(tmpl_player, w, h) },
                    NuxStatus::Ok
                );
                let mut batch_state = OneShotBatch {
                    bytes: &nxcb_owned,
                    applied: false,
                };
                let one_shot = NuxPlayerDriver {
                    struct_size: std::mem::size_of::<NuxPlayerDriver>() as u32,
                    context: ptr::from_mut(&mut batch_state).cast(),
                    drive: Some(one_shot_drive),
                    release: None,
                };
                assert_eq!(
                    unsafe { nux_player_driver_set(tmpl_player, &one_shot) },
                    NuxStatus::Ok
                );
                let mut step_result: *mut NuxPlayerStepResult = ptr::null_mut();
                assert_eq!(
                    unsafe {
                        nux_player_step(tmpl_player, &NuxPlayerStep::default(), &mut step_result)
                    },
                    NuxStatus::Ok
                );
                assert_eq!(
                    unsafe { nux_player_step_result_free(step_result) },
                    NuxStatus::Ok
                );
                assert_eq!(unsafe { nux_player_driver_clear(tmpl_player) }, NuxStatus::Ok);
                assert_eq!(
                    unsafe { nux_file_commit_artboard_instance(file, target_idx, tmpl_ab) },
                    NuxStatus::Ok
                );
                assert_eq!(unsafe { nux_player_free(tmpl_player) }, NuxStatus::Ok);
                assert_eq!(unsafe { nux_artboard_instance_free(tmpl_ab) }, NuxStatus::Ok);
            }
        }

        // Instantiate main page artboard (index 0) and attach `nux_machine_scene_driver`.
        let mut main_ab: *mut NuxArtboardInstance = ptr::null_mut();
        assert_eq!(
            unsafe { nux_artboard_instance_new(file, 0, &mut main_ab) },
            NuxStatus::Ok
        );
        let mut main_player: *mut NuxPlayer = ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_new_default(main_ab, &mut main_player) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { nux_player_layout_size_set(main_player, 240.0, 160.0) },
            NuxStatus::Ok
        );

        let writer_calls = unsafe {
            NuxMachineSceneWriterCalls {
                set_number: Some(std::mem::transmute::<
                    unsafe extern "C" fn(*mut NuxSceneWriter, *const NuxSceneObject, u16, f32, *mut bool) -> NuxStatus,
                    _,
                >(nux_scene_writer_set_number)),
                set_unsigned: Some(std::mem::transmute::<
                    unsafe extern "C" fn(*mut NuxSceneWriter, *const NuxSceneObject, u16, u32, *mut bool) -> NuxStatus,
                    _,
                >(nux_scene_writer_set_unsigned)),
                set_bool: Some(std::mem::transmute::<
                    unsafe extern "C" fn(*mut NuxSceneWriter, *const NuxSceneObject, u16, bool, *mut bool) -> NuxStatus,
                    _,
                >(nux_scene_writer_set_bool)),
                set_color: Some(std::mem::transmute::<
                    unsafe extern "C" fn(*mut NuxSceneWriter, *const NuxSceneObject, u16, u32, *mut bool) -> NuxStatus,
                    _,
                >(nux_scene_writer_set_color)),
                set_text: Some(std::mem::transmute::<
                    unsafe extern "C" fn(*mut NuxSceneWriter, *const NuxSceneObject, u16, NuxStringView, *mut bool) -> NuxStatus,
                    _,
                >(nux_scene_writer_set_text)),
                reset: Some(std::mem::transmute::<
                    unsafe extern "C" fn(*mut NuxSceneWriter, *const NuxSceneObject, *mut bool) -> NuxStatus,
                    _,
                >(nux_scene_writer_reset)),
                mount_row: Some(std::mem::transmute::<
                    unsafe extern "C" fn(*mut NuxSceneWriter, *const NuxSceneObject, NuxByteView, *mut bool) -> NuxStatus,
                    _,
                >(nux_scene_writer_mount_row)),
                remove_row: Some(std::mem::transmute::<
                    unsafe extern "C" fn(*mut NuxSceneWriter, *const NuxSceneObject, NuxByteView, *mut bool) -> NuxStatus,
                    _,
                >(nux_scene_writer_remove_row)),
                move_row: Some(std::mem::transmute::<
                    unsafe extern "C" fn(*mut NuxSceneWriter, *const NuxSceneObject, NuxByteView, usize, *mut bool) -> NuxStatus,
                    _,
                >(nux_scene_writer_move_row)),
                mount_row_from: Some(std::mem::transmute::<
                    unsafe extern "C" fn(*mut NuxSceneWriter, *const NuxSceneObject, NuxByteView, u32, *mut bool) -> NuxStatus,
                    _,
                >(nux_scene_writer_mount_row_from)),
                set_row_input_number: Some(std::mem::transmute::<
                    unsafe extern "C" fn(*mut NuxSceneWriter, *const NuxSceneObject, NuxByteView, NuxStringView, f32, *mut bool) -> NuxStatus,
                    _,
                >(nux_scene_writer_set_row_input_number)),
                apply_commands: Some(std::mem::transmute::<
                    unsafe extern "C" fn(*mut NuxSceneWriter, *const NuxSceneObject, *const u8, usize, *mut NuxSceneCommandOutcome) -> NuxStatus,
                    _,
                >(nux_scene_writer_apply_commands)),
            }
        };

        let mut machine_driver = NuxMachinePlayerDriver {
            struct_size: 0,
            context: ptr::null_mut(),
            drive: None,
            release: None,
        };
        assert_eq!(
            unsafe {
                nux_machine_scene_driver(
                    session,
                    journey,
                    instance,
                    &writer_calls,
                    &mut machine_driver,
                )
            },
            NUX_MACHINE_OK
        );
        let engine_driver: NuxPlayerDriver = unsafe { std::mem::transmute(machine_driver) };
        assert_eq!(
            unsafe { nux_player_driver_set(main_player, &engine_driver) },
            NuxStatus::Ok
        );

        let mut step_result: *mut NuxPlayerStepResult = ptr::null_mut();
        assert_eq!(
            unsafe { nux_player_step(main_player, &NuxPlayerStep::default(), &mut step_result) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { nux_player_step_result_free(step_result) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_artboard_instance_draw(main_ab) }, NuxStatus::Ok);

        assert_eq!(unsafe { nux_player_free(main_player) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_artboard_instance_free(main_ab) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
        assert_eq!(unsafe { nux_machine_session_free(session) }, NUX_MACHINE_OK);

        capture.drawn_colors
    };

    // Without registering referenced component artboards, `self.card` is nil and nothing draws.
    let without = run_with_component_artboards(false);
    assert!(
        !without.contains(&0xff25_63eb) && !without.contains(&0xffe1_1d48),
        "without component artboard registration, Card/Badge must not draw: {without:x?}"
    );

    // With component artboard registration via `nux_machine_scene_component_artboard_*`,
    // BOTH `Card` (#2563eb) and nested `Badge` (#e11d48) instantiate and draw cleanly!
    let with = run_with_component_artboards(true);
    assert!(
        with.contains(&0xff25_63eb),
        "expected Card's #2563eb fill to draw via Input<Component> C-API path: {with:x?}"
    );
    assert!(
        with.contains(&0xffe1_1d48),
        "expected nested Badge's #e11d48 fill to draw via Input<Component> C-API path: {with:x?}"
    );
}
