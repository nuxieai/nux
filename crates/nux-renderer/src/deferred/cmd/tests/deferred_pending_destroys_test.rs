//! Complete deferred_pending_destroys_test.cpp translation at 912312dc.
use super::super::{deferred_replayer::*, deferred_session::DeferredSession};
use super::*;
use nux_ore_metal::{
    context::ContextApi,
    ore_cmd::{
        ore_command_buffer::OreCommandReader,
        ore_commands::{CommandType, DestroyResourcePOD},
    },
    types::{BufferDesc, BufferUsage},
};

fn replay_frame(
    session: &mut DeferredSession,
    replayer: &mut DeferredReplayer,
    sink: &mut TestSink,
) {
    let frame = take_frame(session);
    replayer.replay_frame(&frame, sink);
}

#[test]
fn an_idle_session_strands_destroys_until_they_are_flushed() {
    let mut session = DeferredSession::with_caps(Default::default());
    let mut replayer = DeferredReplayer::default();
    let mut sink = TestSink::default();
    let paint = session.make_render_paint();
    let path = session.make_empty_render_path();
    session
        .screen_renderer(0)
        .borrow_mut()
        .draw_path(path.as_ref(), paint.as_ref());
    replay_frame(&mut session, &mut replayer, &mut sink);
    assert_eq!(replayer.gpu_census().paths, 1);
    assert_eq!(replayer.gpu_census().paints, 1);

    // The handles die without a subsequent frame.
    drop(paint);
    drop(path);
    assert_eq!(replayer.gpu_census().paths, 1);
    assert_eq!(replayer.gpu_census().paints, 1);
    let pending = session.take_pending_destroys();
    assert!(!pending.empty());
    replayer.replay_destroys(&pending.commands, &pending.ore_commands);
    assert_eq!(replayer.gpu_census().paths, 0);
    assert_eq!(replayer.gpu_census().paints, 0);
}

#[test]
fn nothing_queued_takes_nothing() {
    let mut session = DeferredSession::with_caps(Default::default());
    assert!(session.take_pending_destroys().empty());
}

#[test]
fn an_ore_handles_destroy_is_taken_and_replays_outside_a_frame() {
    let mut session = DeferredSession::with_caps(Default::default());
    let mut replayer = DeferredReplayer::default();
    let buffer = session.ore_context.borrow_mut().makeBuffer(&BufferDesc {
        usage: BufferUsage::uniform,
        size: 64,
        data: None,
        immutable: false,
        label: None,
    });
    assert!(buffer.is_some());
    // Creation remains in the stream; only the destroy tail may be taken.
    assert!(session.take_pending_destroys().empty());
    drop(buffer);
    let pending = session.take_pending_destroys();
    assert!(pending.commands.is_empty());
    assert!(!pending.ore_commands.is_empty());

    let mut reader = OreCommandReader::new(&pending.ore_commands, &[]);
    assert_eq!(reader.next(), Some(CommandType::destroyResource));
    let _: DestroyResourcePOD = reader.read();
    assert_eq!(reader.next::<CommandType>(), None);

    // There is no GPU and the buffer was never resident. Both passes still
    // consume the destroy stream cleanly.
    replayer.replay_destroys(&pending.commands, &pending.ore_commands);
    replayer.replay_destroys(&pending.commands, &pending.ore_commands);
    assert_eq!(replayer.gpu_census().live_objects(), 0);
}

#[test]
fn flushed_destroys_replay_again_with_the_next_frame_harmlessly() {
    let mut session = DeferredSession::with_caps(Default::default());
    let mut replayer = DeferredReplayer::default();
    let mut sink = TestSink::default();
    let paint = session.make_render_paint();
    let path = session.make_empty_render_path();
    session
        .screen_renderer(0)
        .borrow_mut()
        .draw_path(path.as_ref(), paint.as_ref());
    replay_frame(&mut session, &mut replayer, &mut sink);
    drop(paint);
    drop(path);
    let pending = session.take_pending_destroys();
    replayer.replay_destroys(&pending.commands, &pending.ore_commands);
    assert_eq!(replayer.gpu_census().live_objects(), 0);

    // Old-generation destroys remain in the stream. Reused IDs must survive
    // replaying those destroys in the next frame.
    let paint2 = session.make_render_paint();
    let path2 = session.make_empty_render_path();
    session
        .screen_renderer(0)
        .borrow_mut()
        .draw_path(path2.as_ref(), paint2.as_ref());
    replay_frame(&mut session, &mut replayer, &mut sink);
    assert_eq!(replayer.gpu_census().paths, 1);
    assert_eq!(replayer.gpu_census().paints, 1);
}

#[test]
fn final_frame_ephemeral_destroys_drained_at_reset_are_taken_and_replayed() {
    let mut session = DeferredSession::with_caps(Default::default());
    let mut replayer = DeferredReplayer::default();
    let mut sink = TestSink::default();

    // Ephemeral 2D and ORE handles created and dropped DURING the final frame
    // have their destroys eagerly emitted into [0..reset_destroys_end] by
    // `take_frame`'s `reset_frame()`.
    let paint = session.make_render_paint();
    let path = session.make_empty_render_path();
    let shader = session.make_linear_gradient(0.0, 0.0, 10.0, 0.0, &[0xffff0000, 0xff00ff00], &[0.0, 1.0]);
    let ore_buf = session.ore_context.borrow_mut().makeBuffer(&BufferDesc {
        usage: BufferUsage::uniform,
        size: 64,
        data: None,
        immutable: false,
        label: None,
    });
    assert!(ore_buf.is_some());
    session
        .screen_renderer(0)
        .borrow_mut()
        .draw_path(path.as_ref(), paint.as_ref());
    drop(path);
    drop(paint);
    drop(shader);
    drop(ore_buf);

    replay_frame(&mut session, &mut replayer, &mut sink);
    assert!(replayer.gpu_census().live_objects() >= 3);

    // Idle teardown must return the reset-emitted destroy prefix so none of
    // those final-frame ephemeral objects remain stranded in the replayer.
    let pending = session.take_pending_destroys();
    assert!(!pending.commands.is_empty());
    assert!(!pending.ore_commands.is_empty());
    replayer.replay_destroys(&pending.commands, &pending.ore_commands);
    assert_eq!(replayer.gpu_census().live_objects(), 0);

    // A second idle drain must not re-emit the already-consumed reset prefix.
    assert!(session.take_pending_destroys().empty());
}

#[test]
fn interleaved_makes_between_reset_and_take_pending_destroys_stay_excluded_and_replay_cleanly() {
    let mut session = DeferredSession::with_caps(Default::default());
    let mut replayer = DeferredReplayer::default();
    let mut sink = TestSink::default();

    // Frame 1 drops ephemeral 2D + ORE resources before `reset_frame()`.
    let old_paint = session.make_render_paint();
    let old_path = session.make_empty_render_path();
    let old_ore = session.ore_context.borrow_mut().makeBuffer(&BufferDesc {
        usage: BufferUsage::uniform,
        size: 64,
        data: None,
        immutable: false,
        label: None,
    });
    session
        .screen_renderer(0)
        .borrow_mut()
        .draw_path(old_path.as_ref(), old_paint.as_ref());
    drop(old_path);
    drop(old_paint);
    drop(old_ore);
    replay_frame(&mut session, &mut replayer, &mut sink);
    assert!(replayer.gpu_census().live_objects() >= 2);

    // A coexisting scene records fresh Make commands BEFORE an idle drain runs.
    let live_paint = session.make_render_paint();
    let live_path = session.make_empty_render_path();
    let live_ore = session.ore_context.borrow_mut().makeBuffer(&BufferDesc {
        usage: BufferUsage::uniform,
        size: 128,
        data: None,
        immutable: false,
        label: None,
    });
    assert!(live_ore.is_some());

    // `take_pending_destroys` must include ONLY the pure-destroy reset prefix
    // (never the interleaved `Make*` commands), so `replay_destroys` clears
    // Frame 1's dead resources without tripping the ORE non-destroy assertion.
    let pending = session.take_pending_destroys();
    assert!(!pending.empty());
    replayer.replay_destroys(&pending.commands, &pending.ore_commands);
    assert_eq!(replayer.gpu_census().live_objects(), 0);

    // Frame 2 replays the coexisting scene's recorded Make commands cleanly.
    session
        .screen_renderer(0)
        .borrow_mut()
        .draw_path(live_path.as_ref(), live_paint.as_ref());
    replay_frame(&mut session, &mut replayer, &mut sink);
    assert_eq!(replayer.gpu_census().paths, 1);
    assert_eq!(replayer.gpu_census().paints, 1);
    drop(live_ore);
    drop(live_path);
    drop(live_paint);
    let pending = session.take_pending_destroys();
    replayer.replay_destroys(&pending.commands, &pending.ore_commands);
    assert_eq!(replayer.gpu_census().live_objects(), 0);
}

#[test]
fn take_pending_destroys_prunes_dead_deferred_images_and_digest_dedups_exact_bytes() {
    let bytes = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/renderer/image_paint/batdude.png"
    ));
    let mut variant = bytes.to_vec();
    variant.push(0);

    let mut session = DeferredSession::with_caps(Default::default());
    let mut replayer = DeferredReplayer::default();
    let mut sink = TestSink::default();

    let first = session.decode_image(bytes).expect("decode first");
    let duplicate = session.decode_image(bytes).expect("dedup identical bytes");
    assert_eq!(first.image_identity(), duplicate.image_identity());
    let distinct = session.decode_image(&variant).expect("decode distinct variant");
    assert_ne!(first.image_identity(), distinct.image_identity());
    assert_eq!(session.live_image_cache_len(), 2);

    replay_frame(&mut session, &mut replayer, &mut sink);
    assert_eq!(replayer.gpu_census().images, 2);

    drop(first);
    drop(duplicate);
    drop(distinct);

    // Idle teardown must immediately prune dead image digest entries and
    // destroy resident decoded images without waiting for another frame.
    let pending = session.take_pending_destroys();
    assert_eq!(session.live_image_cache_len(), 0);
    assert!(!pending.commands.is_empty());
    replayer.replay_destroys(&pending.commands, &pending.ore_commands);
    assert_eq!(replayer.gpu_census().images, 0);
    assert_eq!(replayer.gpu_census().live_objects(), 0);
}

#[cfg(feature = "rive-decoders")]
#[test]
fn failed_image_decode_leaves_zero_stream_bytes_and_zero_cache_entries() {
    let mut session = DeferredSession::with_caps(Default::default());
    assert_eq!(session.stream_bytes(), 0);
    assert_eq!(session.live_image_cache_len(), 0);
    assert!(!session.has_unreplayed_non_destroy_commands());

    let garbage = vec![0xDEu8; 64 * 1024];
    for _ in 0..4 {
        assert!(session.decode_image(&garbage).is_err());
        assert_eq!(session.stream_bytes(), 0);
        assert_eq!(session.live_image_cache_len(), 0);
        assert!(!session.has_unreplayed_non_destroy_commands());
    }
}

#[test]
fn reset_only_drain_preserves_post_reset_pending_destroys_when_unreplayed_commands_exist() {
    let mut session = DeferredSession::with_caps(Default::default());
    let mut replayer = DeferredReplayer::default();
    let mut sink = TestSink::default();

    // Frame 1 materializes one ephemeral path (dropped before `reset_frame`)
    // and one resident path (kept across the frame boundary).
    let ephemeral_path = session.make_empty_render_path();
    let shared_paint = session.make_render_paint();
    let resident_path = session.make_empty_render_path();
    {
        let screen = session.screen_renderer(0);
        let mut screen = screen.borrow_mut();
        screen.draw_path(ephemeral_path.as_ref(), shared_paint.as_ref());
        screen.draw_path(resident_path.as_ref(), shared_paint.as_ref());
    }
    drop(ephemeral_path);
    replay_frame(&mut session, &mut replayer, &mut sink);
    assert_eq!(replayer.gpu_census().paths, 2);
    assert!(!session.has_unreplayed_non_destroy_commands());

    // Record a post-reset non-destroy command referencing `resident_path` and
    // then drop `resident_path` before Frame 2 replays.
    session
        .screen_renderer(0)
        .borrow_mut()
        .draw_path(resident_path.as_ref(), shared_paint.as_ref());
    drop(resident_path);
    assert!(session.has_unreplayed_non_destroy_commands());

    // Reset-only drain reclaims `ephemeral_path` (from the pre-reset prefix)
    // while preserving `resident_path` for Frame 2's unreplayed draw.
    let reset_only = session.take_reset_pending_destroys();
    assert!(!reset_only.commands.is_empty());
    replayer.replay_destroys(&reset_only.commands, &reset_only.ore_commands);
    assert_eq!(replayer.gpu_census().paths, 1);

    // Frame 2 replays the draw against the still-resident path with 0 drops.
    replay_frame(&mut session, &mut replayer, &mut sink);
    assert_eq!(replayer.dropped_draws(), 0);
    assert!(!session.has_unreplayed_non_destroy_commands());

    drop(shared_paint);
    let pending = session.take_pending_destroys();
    replayer.replay_destroys(&pending.commands, &pending.ore_commands);
    assert_eq!(replayer.gpu_census().live_objects(), 0);
}

#[test]
fn discard_unreplayed_and_take_pending_destroys_reclaims_abandoned_blobs_and_prior_live_resources() {
    let png_bytes = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/renderer/image_paint/batdude.png"
    ));
    let mut session = DeferredSession::with_caps(Default::default());
    let mut replayer = DeferredReplayer::default();
    let mut sink = TestSink::default();

    // Frame 1 materializes a live 2D path + ORE buffer in `replayer`.
    let live_path = session.make_empty_render_path();
    let live_ore_buf = session.ore_context.borrow_mut().makeBuffer(&BufferDesc {
        usage: BufferUsage::uniform,
        size: 16,
        data: None,
        immutable: false,
        label: None,
    });
    assert!(live_ore_buf.is_some());
    replay_frame(&mut session, &mut replayer, &mut sink);
    assert_eq!(replayer.gpu_census().paths, 1);

    // Drop the Frame 1 handles (queues destroys) and then simulate a second
    // scene registering a large image + ORE buffer and closing before ever
    // rendering a frame.
    drop(live_path);
    drop(live_ore_buf);
    let abandoned_img = session
        .decode_image(png_bytes)
        .expect("valid PNG header decodes into deferred command stream");
    let abandoned_ore = session.ore_context.borrow_mut().makeBuffer(&BufferDesc {
        usage: BufferUsage::uniform,
        size: 32,
        data: None,
        immutable: false,
        label: None,
    });
    assert!(abandoned_ore.is_some());
    assert!(session.has_unreplayed_non_destroy_commands());
    assert!(session.stream_bytes() >= png_bytes.len() as u64);
    assert_eq!(session.live_image_cache_len(), 1);
    drop(abandoned_img);
    drop(abandoned_ore);

    // Discarding the abandoned recording must free all unreplayed commands/blobs,
    // prune the image cache, and return destroys for the previously-replayed
    // live resources while safely ignoring never-replayed abandoned IDs.
    let pending = session.discard_unreplayed_and_take_pending_destroys();
    assert!(!pending.empty());
    assert_eq!(session.stream_bytes(), 0);
    assert!(!session.recorded_this_frame());
    assert!(!session.has_unreplayed_non_destroy_commands());
    assert_eq!(session.live_image_cache_len(), 0);

    replayer.replay_destroys(&pending.commands, &pending.ore_commands);
    assert_eq!(replayer.gpu_census().live_objects(), 0);
}

#[test]
fn discard_unreplayed_drains_destroys_from_ore_recording_owners() {
    let png_bytes = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/renderer/image_paint/batdude.png"
    ));
    let mut session = DeferredSession::with_caps(Default::default());
    let mut replayer = DeferredReplayer::default();
    let mut sink = TestSink::default();

    // Frame 1 materializes a deferred image in `replayer`.
    let image = session
        .decode_image(png_bytes)
        .expect("decode image for recording-owner test");
    replay_frame(&mut session, &mut replayer, &mut sink);
    assert_eq!(replayer.gpu_census().images, 1);

    // Hand the sole surviving handle to the ORE recording owner list, then
    // discard the abandoned recording without rendering a second frame.
    session
        .ore_context
        .borrow_mut()
        .keepWithRecording(std::rc::Rc::new(image));
    assert_eq!(session.live_image_cache_len(), 1);

    let pending = session.discard_unreplayed_and_take_pending_destroys();
    assert!(
        !pending.commands.is_empty(),
        "destroys queued when ORE recording owners drop must be collected on the same discard"
    );
    assert_eq!(session.live_image_cache_len(), 0);
    assert_eq!(session.stream_bytes(), 0);
    assert!(session.take_pending_destroys().empty());

    replayer.replay_destroys(&pending.commands, &pending.ore_commands);
    assert_eq!(replayer.gpu_census().images, 0);
    assert_eq!(replayer.gpu_census().live_objects(), 0);
}
