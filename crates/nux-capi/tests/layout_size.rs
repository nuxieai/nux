use nux_capi::*;
use std::ptr;

struct LayoutHandles {
    file: *mut NuxFile,
    artboard: *mut NuxArtboardInstance,
    player: *mut NuxPlayer,
}

impl LayoutHandles {
    fn new() -> Self {
        let mut file = ptr::null_mut();
        let mut artboard = ptr::null_mut();
        let mut player = ptr::null_mut();
        unsafe {
            assert_eq!(
                nux_file_new_empty(400.0, 400.0, &NuxRenderCallbacks::default(), &mut file),
                NuxStatus::Ok
            );
            assert_eq!(
                nux_artboard_instance_new(file, 0, &mut artboard),
                NuxStatus::Ok
            );
            assert_eq!(nux_player_new_static(artboard, &mut player), NuxStatus::Ok);
            assert_eq!(nux_player_enable_semantics(player), NuxStatus::Ok);
        }
        Self {
            file,
            artboard,
            player,
        }
    }

    fn set(&self, width: f32, height: f32) -> NuxStatus {
        unsafe { nux_player_layout_size_set(self.player, width, height) }
    }

    fn step(&self) -> NuxPlayerSchedulingInfo {
        let mut result = ptr::null_mut();
        let mut scheduling = NuxPlayerSchedulingInfo::default();
        unsafe {
            assert_eq!(
                nux_player_step(self.player, &NuxPlayerStep::default(), &mut result),
                NuxStatus::Ok
            );
            assert_eq!(
                nux_player_step_result_scheduling(result, &mut scheduling),
                NuxStatus::Ok
            );
            assert_eq!(nux_player_step_result_free(result), NuxStatus::Ok);
            assert_eq!(
                nux_player_acknowledge_presented(self.player, scheduling.render_revision),
                NuxStatus::Ok
            );
        }
        scheduling
    }

    fn size(&self) -> (f32, f32) {
        let mut size = NuxPlayerLayoutSize::default();
        assert_eq!(
            unsafe { nux_player_layout_size(self.player, &mut size) },
            NuxStatus::Ok
        );
        (size.width, size.height)
    }
}

impl Drop for LayoutHandles {
    fn drop(&mut self) {
        unsafe {
            assert_eq!(nux_player_free(self.player), NuxStatus::Ok);
            assert_eq!(nux_artboard_instance_free(self.artboard), NuxStatus::Ok);
            assert_eq!(nux_file_free(self.file), NuxStatus::Ok);
        }
    }
}

#[test]
fn layout_size_refuses_invalid_inputs_without_changing_size_or_revision() {
    let scene = LayoutHandles::new();
    assert_eq!(scene.set(300.0, 600.0), NuxStatus::Ok);
    let revision = scene.step().render_revision;
    for (width, height) in [
        (0.0, 600.0),
        (-1.0, 600.0),
        (f32::NAN, 600.0),
        (f32::INFINITY, 600.0),
        (300.0, f32::NAN),
        (300.0, f32::INFINITY),
        (300.0, 0.0),
        (300.0, -1.0),
    ] {
        assert_eq!(scene.set(width, height), NuxStatus::InvalidArgument);
        assert_eq!(scene.size(), (300.0, 600.0));
        assert_eq!(scene.step().render_revision, revision);
    }
    assert_eq!(scene.set(300.0, 600.0), NuxStatus::Ok);
    assert_eq!(scene.step().render_revision, revision);
}

#[test]
fn layout_size_checks_nulls_and_output_prefix() {
    let scene = LayoutHandles::new();
    let mut size = NuxPlayerLayoutSize::default();
    unsafe {
        assert_eq!(
            nux_player_layout_size_set(ptr::null_mut(), 300.0, 600.0),
            NuxStatus::NullArgument
        );
        assert_eq!(
            nux_player_layout_size(ptr::null(), &mut size),
            NuxStatus::NullArgument
        );
        assert_eq!(
            nux_player_layout_size(scene.player, ptr::null_mut()),
            NuxStatus::NullArgument
        );
        size.struct_size = 8;
        assert_eq!(
            nux_player_layout_size(scene.player, &mut size),
            NuxStatus::InvalidStructSize
        );
        size.struct_size = 12;
        assert_eq!(
            nux_player_layout_size(scene.player, &mut size),
            NuxStatus::Ok
        );
    }
}

#[test]
fn layout_size_accepts_large_finite_dimensions() {
    let scene = LayoutHandles::new();
    assert_eq!(scene.set(1.0e20, 1.0e20), NuxStatus::Ok);
    scene.step();
    assert_eq!(scene.size(), (1.0e20, 1.0e20));
    assert_eq!(scene.set(300.0, 600.0), NuxStatus::Ok);
    scene.step();
    assert_eq!(scene.size(), (300.0, 600.0));
}

#[test]
fn pixel_ratio_set_validates_inputs_and_invalidates_only_on_change() {
    let scene = LayoutHandles::new();
    let initial_revision = scene.step().render_revision;

    // Null handle check.
    assert_eq!(
        unsafe { nux_player_pixel_ratio_set(ptr::null_mut(), 2.0) },
        NuxStatus::NullArgument
    );

    // Non-positive or non-finite values are rejected without bumping revision.
    for invalid in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(
            unsafe { nux_player_pixel_ratio_set(scene.player, invalid) },
            NuxStatus::InvalidArgument
        );
        assert_eq!(scene.step().render_revision, initial_revision);
    }

    // Setting the default 1.0 ratio is a no-op and preserves the presented revision.
    assert_eq!(
        unsafe { nux_player_pixel_ratio_set(scene.player, 1.0) },
        NuxStatus::Ok
    );
    let unchanged = scene.step();
    assert!(!unchanged.render_required);
    assert_eq!(unchanged.render_revision, initial_revision);

    // Changing 1.0 -> 3.0 invalidates the rendered frame cleanly.
    assert_eq!(
        unsafe { nux_player_pixel_ratio_set(scene.player, 3.0) },
        NuxStatus::Ok
    );
    let mut snap = ptr::null_mut();
    assert_eq!(
        unsafe { nux_player_semantic_snapshot(scene.player, &mut snap) },
        NuxStatus::HandleMismatch
    );
    let after_3x = scene.step();
    assert!(after_3x.render_required);
    assert!(after_3x.render_revision > initial_revision);
    // After step + acknowledge_presented, semantic capture succeeds again.
    assert_eq!(
        unsafe { nux_player_semantic_snapshot(scene.player, &mut snap) },
        NuxStatus::Ok
    );
    assert_eq!(unsafe { nux_semantic_snapshot_free(snap) }, NuxStatus::Ok);

    // Repeating 3.0 is idempotent and preserves the presented snapshot.
    assert_eq!(
        unsafe { nux_player_pixel_ratio_set(scene.player, 3.0) },
        NuxStatus::Ok
    );
    assert_eq!(
        unsafe { nux_player_semantic_snapshot(scene.player, &mut snap) },
        NuxStatus::Ok
    );
    assert_eq!(unsafe { nux_semantic_snapshot_free(snap) }, NuxStatus::Ok);

    // Mid-session switch 3.0 -> 2.0 invalidates and settles cleanly.
    assert_eq!(
        unsafe { nux_player_pixel_ratio_set(scene.player, 2.0) },
        NuxStatus::Ok
    );
    let after_2x = scene.step();
    assert!(after_2x.render_required);
    assert!(after_2x.render_revision > after_3x.render_revision);
    assert_eq!(
        unsafe { nux_player_semantic_snapshot(scene.player, &mut snap) },
        NuxStatus::Ok
    );
    assert_eq!(unsafe { nux_semantic_snapshot_free(snap) }, NuxStatus::Ok);
}
