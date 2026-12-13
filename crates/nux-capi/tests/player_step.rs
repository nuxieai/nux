#![allow(
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    reason = "C-ABI conformance tests use bounded fixture counters and explicit teardown"
)]

use nux_capi::*;
use std::path::PathBuf;
use std::process::Command;

fn fixture_bytes(name: &str) -> Vec<u8> {
    let fixture = PathBuf::from(
        std::env::var_os("NUX_RUNTIME_DIR")
            .or_else(|| std::env::var_os("RIVE_RUNTIME_DIR"))
            .unwrap_or_else(|| "/Users/levi/dev/oss/rive-runtime".into()),
    )
    .join("tests/unit_tests/assets")
    .join(name);
    std::fs::read(fixture).expect("read fixture")
}

fn view(value: &str) -> NuxStringView {
    NuxStringView {
        data: value.as_ptr().cast(),
        len: value.len(),
    }
}

fn owned(value: NuxStringView) -> String {
    if value.len == 0 {
        return String::new();
    }
    let bytes = unsafe { std::slice::from_raw_parts(value.data.cast::<u8>(), value.len) };
    std::str::from_utf8(bytes).unwrap().to_owned()
}

fn import(name: &str) -> *mut NuxFile {
    let bytes = fixture_bytes(name);
    let callbacks = NuxRenderCallbacks::default();
    let mut file = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_file_import(bytes.as_ptr(), bytes.len(), &callbacks, &mut file) },
        NuxStatus::Ok
    );
    file
}

fn artboard(file: *mut NuxFile, index: usize) -> *mut NuxArtboardInstance {
    let mut instance = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_artboard_instance_new(file, index, &mut instance) },
        NuxStatus::Ok
    );
    instance
}

fn state_player(instance: *mut NuxArtboardInstance, name: &str) -> *mut NuxPlayer {
    let mut player = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_state_machine_named(instance, view(name), &mut player) },
        NuxStatus::Ok
    );
    player
}

fn step(
    player: *mut NuxPlayer,
    inputs: &[NuxPlayerInputChange],
    pointers: &[NuxPlayerPointerEvent],
    elapsed_seconds: f32,
) -> (NuxStatus, *mut NuxPlayerStepResult) {
    let operation = NuxPlayerStep {
        struct_size: std::mem::size_of::<NuxPlayerStep>() as u32,
        correlation_id: 0,
        inputs: inputs.as_ptr(),
        input_count: inputs.len(),
        pointers: pointers.as_ptr(),
        pointer_count: pointers.len(),
        elapsed_seconds,
        focus_inputs: std::ptr::null(),
        focus_input_count: 0,
        text_edits: std::ptr::null(),
        text_edit_count: 0,
    };
    let mut result = std::ptr::null_mut();
    let status = unsafe { nux_player_step(player, &operation, &mut result) };
    (status, result)
}

fn info(result: *mut NuxPlayerStepResult) -> NuxPlayerStepInfo {
    let mut info = NuxPlayerStepInfo::default();
    assert_eq!(
        unsafe { nux_player_step_result_info(result, &mut info) },
        NuxStatus::Ok
    );
    info
}

fn scheduling(result: *mut NuxPlayerStepResult) -> NuxPlayerSchedulingInfo {
    let mut scheduling = NuxPlayerSchedulingInfo::default();
    assert_eq!(
        unsafe { nux_player_step_result_scheduling(result, &mut scheduling) },
        NuxStatus::Ok
    );
    scheduling
}

fn animation_name(file: *const NuxFile, artboard_index: usize, index: usize) -> String {
    let mut name = NuxStringView::default();
    assert_eq!(
        unsafe { nux_file_artboard_animation_name(file, artboard_index, index, &mut name) },
        NuxStatus::Ok
    );
    owned(name)
}

#[test]
fn static_player_scheduling_is_independent_from_cpp_keep_going() {
    let file = import("smi_test.riv");
    let instance = artboard(file, 1);
    let mut player = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_static(instance, &mut player) },
        NuxStatus::Ok
    );

    let (status, result) = step(player, &[], &[], 0.0);
    assert_eq!(status, NuxStatus::Ok);
    assert!(info(result).keep_going, "pinned C++ StaticScene stays true");
    let initial_scheduling = scheduling(result);
    assert!(
        initial_scheduling.dirty,
        "the first zero-time settlement commits the initial runtime snapshot"
    );
    assert!(initial_scheduling.settled);
    assert!(initial_scheduling.render_required);
    assert!(!initial_scheduling.has_wake_deadline);
    assert_eq!(
        initial_scheduling.wake_deadline_clock,
        NuxMonotonicClockDomain::Unspecified
    );
    assert_eq!(initial_scheduling.wake_deadline_monotonic_ns, 0);
    assert_ne!(initial_scheduling.render_revision, 0);

    assert_eq!(
        unsafe { nux_player_acknowledge_presented(player, initial_scheduling.render_revision) },
        NuxStatus::Ok
    );
    let (status, settled_result) = step(player, &[], &[], 1.0);
    assert_eq!(status, NuxStatus::Ok);
    let settled = scheduling(settled_result);
    assert!(!settled.dirty);
    assert!(settled.settled);
    assert!(!settled.render_required);
    assert_eq!(settled.render_revision, initial_scheduling.render_revision);

    unsafe {
        nux_player_step_result_free(settled_result);
        nux_player_step_result_free(result);
        nux_player_free(player);
        nux_artboard_instance_free(instance);
        nux_file_free(file);
    }
}

#[test]
fn linear_step_invalidates_the_presented_revision_and_rejects_stale_acknowledgement() {
    let file = import("smi_test.riv");
    let instance = artboard(file, 1);
    let timeline = animation_name(file, 1, 0);
    let mut player = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_linear_animation_named(instance, view(&timeline), &mut player) },
        NuxStatus::Ok
    );

    let (status, initial) = step(player, &[], &[], 0.0);
    assert_eq!(status, NuxStatus::Ok);
    let initial_scheduling = scheduling(initial);
    assert_eq!(
        unsafe { nux_player_acknowledge_presented(player, initial_scheduling.render_revision) },
        NuxStatus::Ok
    );

    let (status, advanced) = step(player, &[], &[], 0.25);
    assert_eq!(status, NuxStatus::Ok);
    let advanced_scheduling = scheduling(advanced);
    assert!(advanced_scheduling.dirty);
    assert!(!advanced_scheduling.settled);
    assert!(advanced_scheduling.render_required);
    assert!(advanced_scheduling.render_revision > initial_scheduling.render_revision);
    assert!(!advanced_scheduling.has_wake_deadline);
    assert_eq!(
        unsafe { nux_player_acknowledge_presented(player, initial_scheduling.render_revision) },
        NuxStatus::HandleMismatch
    );
    assert_eq!(
        unsafe { nux_player_acknowledge_presented(player, advanced_scheduling.render_revision) },
        NuxStatus::Ok
    );

    unsafe {
        nux_player_step_result_free(advanced);
        nux_player_step_result_free(initial);
        nux_player_free(player);
        nux_artboard_instance_free(instance);
        nux_file_free(file);
    }
}

#[test]
fn legacy_state_machine_mutation_invalidates_a_player_ack_on_the_shared_occurrence() {
    let file = import("smi_test.riv");
    let instance = artboard(file, 1);
    let mut player = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_static(instance, &mut player) },
        NuxStatus::Ok
    );
    let (status, initial) = step(player, &[], &[], 0.0);
    assert_eq!(status, NuxStatus::Ok);
    let revision = scheduling(initial).render_revision;
    assert_eq!(
        unsafe { nux_player_acknowledge_presented(player, revision) },
        NuxStatus::Ok
    );

    let mut machine = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_state_machine_instance_new(instance, 0, &mut machine) },
        NuxStatus::Ok
    );
    let bool_name = std::ffi::CString::new("bool").unwrap();
    assert_eq!(
        unsafe { nux_state_machine_instance_set_bool(machine, bool_name.as_ptr(), true) },
        NuxStatus::Ok
    );
    assert_eq!(
        unsafe { nux_player_acknowledge_presented(player, revision) },
        NuxStatus::HandleMismatch
    );
    let (status, after_input) = step(player, &[], &[], 0.0);
    assert_eq!(status, NuxStatus::Ok);
    let after_input_revision = scheduling(after_input).render_revision;
    assert_eq!(
        unsafe { nux_player_acknowledge_presented(player, after_input_revision) },
        NuxStatus::Ok
    );
    let mut changed = false;
    assert_eq!(
        unsafe { nux_state_machine_instance_advance(instance, machine, 0.016, &mut changed) },
        NuxStatus::Ok
    );
    assert!(changed);
    assert_eq!(
        unsafe { nux_player_acknowledge_presented(player, after_input_revision) },
        NuxStatus::HandleMismatch
    );

    unsafe {
        nux_state_machine_instance_free(machine);
        nux_player_step_result_free(after_input);
        nux_player_step_result_free(initial);
        nux_player_free(player);
        nux_artboard_instance_free(instance);
        nux_file_free(file);
    }
}

#[test]
fn scheduling_snapshot_is_prefix_safe_and_requires_a_successful_step() {
    #[repr(C)]
    struct ExtendedScheduling {
        prefix: NuxPlayerSchedulingInfo,
        suffix_canary: u64,
    }

    let file = import("smi_test.riv");
    let instance = artboard(file, 1);
    let mut player = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_static(instance, &mut player) },
        NuxStatus::Ok
    );
    let (status, result) = step(player, &[], &[], 0.0);
    assert_eq!(status, NuxStatus::Ok);

    let mut undersized = NuxPlayerSchedulingInfo::default();
    undersized.struct_size = (NUX_PLAYER_SCHEDULING_INFO_V3_MIN_SIZE - 1) as u32;
    assert_eq!(
        unsafe { nux_player_step_result_scheduling(result, &mut undersized) },
        NuxStatus::InvalidStructSize
    );

    let mut extended = ExtendedScheduling {
        prefix: NuxPlayerSchedulingInfo::default(),
        suffix_canary: 0x5a5a_a5a5_1122_3344,
    };
    extended.prefix.struct_size = std::mem::size_of::<ExtendedScheduling>() as u32;
    assert_eq!(
        unsafe { nux_player_step_result_scheduling(result, &mut extended.prefix) },
        NuxStatus::Ok
    );
    assert_eq!(
        extended.prefix.struct_size as usize,
        std::mem::size_of::<NuxPlayerSchedulingInfo>()
    );
    assert_eq!(extended.suffix_canary, 0x5a5a_a5a5_1122_3344);
    assert_eq!(
        unsafe { nux_player_acknowledge_presented(player, extended.prefix.render_revision) },
        NuxStatus::Ok
    );

    let invalid_step = NuxPlayerStep {
        struct_size: (NUX_PLAYER_STEP_V3_MIN_SIZE - 1) as u32,
        ..NuxPlayerStep::default()
    };
    let mut failure = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_step(player, &invalid_step, &mut failure) },
        NuxStatus::InvalidStructSize
    );
    let mut failure_scheduling = NuxPlayerSchedulingInfo::default();
    assert_eq!(
        unsafe { nux_player_step_result_scheduling(failure, &mut failure_scheduling) },
        NuxStatus::InvalidStructSize
    );
    let (status, after_failure) = step(player, &[], &[], 1.0);
    assert_eq!(status, NuxStatus::Ok);
    let after_failure_scheduling = scheduling(after_failure);
    assert!(!after_failure_scheduling.dirty);
    assert!(!after_failure_scheduling.render_required);
    assert_eq!(
        after_failure_scheduling.render_revision,
        extended.prefix.render_revision
    );

    unsafe {
        nux_player_step_result_free(after_failure);
        nux_player_step_result_free(failure);
        nux_player_step_result_free(result);
        nux_player_free(player);
        nux_artboard_instance_free(instance);
        nux_file_free(file);
    }
}

#[test]
fn invalid_input_batch_is_rejected_before_any_value_is_committed() {
    let file = import("smi_test.riv");
    let instance = artboard(file, 1);
    let player = state_player(instance, "State Machine 1");

    let rejected = [
        NuxPlayerInputChange {
            kind: NuxPlayerInputKind::Bool as u32,
            name: view("bool"),
            bool_value: 1,
            number_value: 0.0,
        },
        NuxPlayerInputChange {
            kind: NuxPlayerInputKind::Number as u32,
            name: view("missing"),
            bool_value: 0,
            number_value: 42.0,
        },
    ];
    let (status, result) = step(player, &rejected, &[], 0.0);
    assert_eq!(status, NuxStatus::NotFound);
    assert!(!result.is_null());
    let mut result_status = NuxStatus::Ok;
    assert_eq!(
        unsafe { nux_player_step_result_status(result, &mut result_status) },
        NuxStatus::Ok
    );
    assert_eq!(result_status, NuxStatus::NotFound);
    unsafe { nux_player_step_result_free(result) };

    // Compare the next operation with an untouched player over a second
    // occurrence. If the first bool leaked from the rejected batch, resetting
    // it would produce a different advance/state-change result.
    let control_instance = artboard(file, 1);
    let control_player = state_player(control_instance, "State Machine 1");
    let reset = [NuxPlayerInputChange {
        kind: NuxPlayerInputKind::Bool as u32,
        name: view("bool"),
        bool_value: 0,
        number_value: 0.0,
    }];
    let (status, result) = step(player, &reset, &[], 0.0);
    assert_eq!(status, NuxStatus::Ok);
    let mut info = NuxPlayerStepInfo::default();
    assert_eq!(
        unsafe { nux_player_step_result_info(result, &mut info) },
        NuxStatus::Ok
    );
    assert_eq!(info.state_change_count, 1);
    for index in 0..info.state_change_count {
        let mut change = NuxPlayerStateChangeView::default();
        assert_eq!(
            unsafe { nux_player_step_result_state_change(result, index, &mut change) },
            NuxStatus::Ok
        );
        assert_eq!(change.layer_index, index);
        assert_eq!(
            change.state_core_type,
            u32::from(
                nuxie_schema::definition_by_name("AnimationState")
                    .unwrap()
                    .type_key
                    .int
            )
        );
    }
    let (control_status, control_result) = step(control_player, &reset, &[], 0.0);
    assert_eq!(control_status, NuxStatus::Ok);
    let mut control_info = NuxPlayerStepInfo::default();
    assert_eq!(
        unsafe { nux_player_step_result_info(control_result, &mut control_info) },
        NuxStatus::Ok
    );
    assert_eq!(info.keep_going, control_info.keep_going);
    assert_eq!(info.state_change_count, control_info.state_change_count);
    assert_eq!(info.event_count, control_info.event_count);

    unsafe {
        nux_player_step_result_free(result);
        nux_player_step_result_free(control_result);
        nux_player_free(control_player);
        nux_artboard_instance_free(control_instance);
        nux_player_free(player);
        nux_artboard_instance_free(instance);
        nux_file_free(file);
    }
}

#[test]
fn step_validates_bounds_and_player_kind_without_mutating() {
    let file = import("circle_clips.riv");
    let instance = artboard(file, 0);
    let mut player = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_new_default(instance, &mut player) },
        NuxStatus::Ok
    );
    let input = [NuxPlayerInputChange {
        kind: NuxPlayerInputKind::Trigger as u32,
        name: view("anything"),
        bool_value: 0,
        number_value: 0.0,
    }];
    let (status, result) = step(player, &input, &[], 0.0);
    assert_eq!(status, NuxStatus::NotFound);
    assert!(!result.is_null());
    unsafe { nux_player_step_result_free(result) };

    let (status, result) = step(player, &[], &[], f32::NAN);
    assert_eq!(status, NuxStatus::InvalidArgument);
    assert!(!result.is_null());
    unsafe {
        nux_player_step_result_free(result);
        nux_player_free(player);
        nux_artboard_instance_free(instance);
        nux_file_free(file);
    }
}

#[test]
fn step_rejects_invalid_wire_values_and_bounds_before_dispatch() {
    let file = import("smi_test.riv");
    let instance = artboard(file, 1);
    let player = state_player(instance, "State Machine 1");

    for input in [
        NuxPlayerInputChange {
            kind: u32::MAX,
            name: view("bool"),
            bool_value: 0,
            number_value: 0.0,
        },
        NuxPlayerInputChange {
            kind: NUX_PLAYER_INPUT_KIND_BOOL,
            name: view("bool"),
            bool_value: 2,
            number_value: 0.0,
        },
    ] {
        let (status, result) = step(player, &[input], &[], 0.0);
        assert_eq!(status, NuxStatus::InvalidArgument);
        assert_eq!(
            unsafe { nux_player_step_result_free(result) },
            NuxStatus::Ok
        );
    }

    let oversized_name = vec![b'x'; NUX_PLAYER_STEP_MAX_INPUT_NAME_BYTES + 1];
    let input = NuxPlayerInputChange {
        kind: NUX_PLAYER_INPUT_KIND_BOOL,
        name: NuxStringView {
            data: oversized_name.as_ptr().cast(),
            len: oversized_name.len(),
        },
        bool_value: 1,
        number_value: 0.0,
    };
    let (status, result) = step(player, &[input], &[], 0.0);
    assert_eq!(status, NuxStatus::LimitExceeded);
    assert_eq!(
        unsafe { nux_player_step_result_free(result) },
        NuxStatus::Ok
    );

    for pointer in [
        NuxPlayerPointerEvent {
            kind: u32::MAX,
            x: 0.0,
            y: 0.0,
            pointer_id: 0,
            timestamp_seconds: 0.0,
        },
        NuxPlayerPointerEvent {
            kind: NUX_PLAYER_POINTER_KIND_DOWN,
            x: 0.0,
            y: 0.0,
            pointer_id: 0,
            timestamp_seconds: f32::NAN,
        },
    ] {
        let (status, result) = step(player, &[], &[pointer], 0.0);
        assert_eq!(status, NuxStatus::InvalidArgument);
        assert_eq!(
            unsafe { nux_player_step_result_free(result) },
            NuxStatus::Ok
        );
    }

    let oversized = NuxPlayerStep {
        pointer_count: NUX_PLAYER_STEP_MAX_POINTERS + 1,
        ..NuxPlayerStep::default()
    };
    let mut result = std::ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_step(player, &oversized, &mut result) },
        NuxStatus::LimitExceeded
    );
    assert_eq!(
        unsafe { nux_player_step_result_free(result) },
        NuxStatus::Ok
    );

    let undersized = NuxPlayerStep {
        struct_size: (NUX_PLAYER_STEP_V3_MIN_SIZE - 1) as u32,
        ..NuxPlayerStep::default()
    };
    assert_eq!(
        unsafe { nux_player_step(player, &undersized, &mut result) },
        NuxStatus::InvalidStructSize
    );
    assert_eq!(
        unsafe { nux_player_step_result_free(result) },
        NuxStatus::Ok
    );

    unsafe {
        nux_player_free(player);
        nux_artboard_instance_free(instance);
        nux_file_free(file);
    }
}

#[test]
fn step_accepts_nonzero_timestamps_for_every_pointer_kind() {
    let file = import("smi_test.riv");
    let instance = artboard(file, 1);
    let player = state_player(instance, "State Machine 1");

    for (kind, timestamp_seconds) in [
        (NUX_PLAYER_POINTER_KIND_DOWN, 1.0),
        (NUX_PLAYER_POINTER_KIND_MOVE, 2.0),
        (NUX_PLAYER_POINTER_KIND_UP, 3.0),
        (NUX_PLAYER_POINTER_KIND_EXIT, 4.0),
    ] {
        let pointer = NuxPlayerPointerEvent {
            kind,
            x: 5.0,
            y: 6.0,
            pointer_id: 7,
            timestamp_seconds,
        };
        let (status, result) = step(player, &[], &[pointer], 0.0);
        assert_eq!(status, NuxStatus::Ok, "pointer kind {kind}");
        assert_eq!(
            unsafe { nux_player_step_result_free(result) },
            NuxStatus::Ok
        );
    }

    assert_eq!(unsafe { nux_player_free(player) }, NuxStatus::Ok);
    assert_eq!(
        unsafe { nux_artboard_instance_free(instance) },
        NuxStatus::Ok
    );
    assert_eq!(unsafe { nux_file_free(file) }, NuxStatus::Ok);
}

#[test]
fn semantic_snapshot_requires_presented_occurrence_and_survives_player_release() {
    let file = import("smi_test.riv");
    let instance = artboard(file, 1);
    let other_instance = artboard(file, 1);
    let mut player = std::ptr::null_mut();
    let mut other = std::ptr::null_mut();
    unsafe {
        assert_eq!(nux_player_new_static(instance, &mut player), NuxStatus::Ok);
        assert_eq!(
            nux_player_new_static(other_instance, &mut other),
            NuxStatus::Ok
        );
        assert_eq!(nux_player_enable_semantics(player), NuxStatus::Ok);
        let mut snapshot = std::ptr::null_mut();
        assert_eq!(
            nux_player_semantic_snapshot(player, &mut snapshot),
            NuxStatus::HandleMismatch
        );
        assert!(snapshot.is_null());
        let (status, result) = step(player, &[], &[], 0.0);
        assert_eq!(status, NuxStatus::Ok);
        let revision = scheduling(result).render_revision;
        assert_eq!(
            nux_player_acknowledge_presented(player, revision),
            NuxStatus::Ok
        );
        assert_eq!(
            nux_player_semantic_snapshot(player, &mut snapshot),
            NuxStatus::Ok
        );
        assert_eq!(
            nux_player_validate_semantic_snapshot(player, snapshot),
            NuxStatus::Ok
        );
        assert_eq!(
            nux_player_validate_semantic_snapshot(other, snapshot),
            NuxStatus::HandleMismatch
        );
        assert_eq!(nux_player_step_result_free(result), NuxStatus::Ok);
        assert_eq!(nux_player_free(player), NuxStatus::Ok);
        assert_eq!(nux_player_free(other), NuxStatus::Ok);
        assert_eq!(nux_artboard_instance_free(instance), NuxStatus::Ok);
        assert_eq!(nux_artboard_instance_free(other_instance), NuxStatus::Ok);
        assert_eq!(nux_file_free(file), NuxStatus::Ok);
        let mut info = NuxSemanticSnapshotInfo {
            struct_size: std::mem::size_of::<NuxSemanticSnapshotInfo>() as u32,
            ..Default::default()
        };
        assert_eq!(
            nux_semantic_snapshot_info(snapshot, &mut info),
            NuxStatus::Ok
        );
        assert_eq!(info.render_revision, revision);
        assert_eq!(nux_semantic_snapshot_free(snapshot), NuxStatus::Ok);
    }
}
