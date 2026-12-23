//! A reclaimed decoder resumes at the position the video kept (UNIV-5927).
//!
//! A host that can no longer show a video closes its decoder and calls
//! nux_player_video_reclaim_decoder; when it can show the video again it opens
//! a new decoder with the returned generation. The video keeps its position
//! through the reclaim, and the new decoder's ready observation seeks to it
//! before playing. A new platform player starts at time 0, and its first
//! picture can reach the runtime before the host has seen it ready (the iOS
//! SDK's tick reads the player's status before its frame path). That picture
//! must not replace the kept position, so the runtime refuses the new
//! decoder's pictures until its ready. A first open has no kept position: it
//! shows a picture that arrives before ready, and seeks nowhere.
use nux::video::playback::{DecoderAction, Playback, PlaybackSettings, SuspensionReason};

const FPS: f64 = 30.0;

/// VideoPlayer's <video autoplay loop muted>.
fn clip_settings() -> PlaybackSettings {
    PlaybackSettings {
        autoplay: true,
        looping: true,
        muted: true,
        ..Default::default()
    }
}

/// A decoder that opened, played and presented clip frames 0..=last.
fn playing_through(last: u32) -> Playback {
    let mut playback = Playback::new(clip_settings());
    let generation = playback.generation();
    let opened = playback.opened(generation, 4.0);
    assert!(opened.contains(&DecoderAction::Play), "{opened:?}");
    playback.observed_playing(generation);
    for frame in 0..=last {
        assert!(playback.accept_frame(generation, f64::from(frame) / FPS));
    }
    playback
}

/// What nux_player_video_reclaim_decoder does to playback for one call: a new
/// generation, then the allocation's resource suspension (a poster suspends,
/// a platform-managed decoder resumes).
fn reclaim(playback: &mut Playback, blocked: bool) -> u64 {
    let generation = playback.reclaim_decoder().unwrap();
    let _ = playback.update_suspension(SuspensionReason::Resources, blocked);
    generation
}

/// The host closes the decoder (the pool answers poster), then admits the
/// video again and opens a new decoder.
fn closed_and_reopened(playback: &mut Playback) -> u64 {
    reclaim(playback, true);
    reclaim(playback, false)
}

fn seeks(actions: &[DecoderAction]) -> Vec<f64> {
    actions
        .iter()
        .filter_map(|action| match action {
            DecoderAction::Seek { seconds, .. } => Some(*seconds),
            _ => None,
        })
        .collect()
}

fn assert_seeks_then_plays(actions: &[DecoderAction]) {
    let seek = actions
        .iter()
        .position(|action| matches!(action, DecoderAction::Seek { .. }));
    let play = actions
        .iter()
        .position(|action| *action == DecoderAction::Play);
    assert!(
        matches!((seek, play), (Some(seek), Some(play)) if seek < play),
        "seek, then play: {actions:?}"
    );
}

#[test]
fn a_reopened_decoder_ready_first_seeks_to_the_kept_position() {
    let mut playback = playing_through(54);
    let kept = playback.position();
    assert_eq!(kept, 54.0 / FPS);
    let before = playback.generation();
    let reopened = closed_and_reopened(&mut playback);
    assert_eq!(reopened, before + 2);
    assert_eq!(playback.position(), kept, "the reclaim keeps the position");
    let actions = playback.opened(reopened, 4.0);
    assert_eq!(seeks(&actions), vec![kept], "{actions:?}");
    assert_seeks_then_plays(&actions);
}

#[test]
fn an_early_first_picture_does_not_replace_the_kept_position() {
    let mut playback = playing_through(57);
    let kept = playback.position();
    assert_eq!(kept, 57.0 / FPS);
    let reopened = closed_and_reopened(&mut playback);
    // The new decoder starts at time 0, and its first picture arrives before
    // the host has seen it ready.
    assert!(
        !playback.accept_frame(reopened, 0.0),
        "the new decoder's picture before ready is refused"
    );
    assert_eq!(playback.position(), kept, "the kept position stays");
    let actions = playback.opened(reopened, 4.0);
    assert_eq!(
        seeks(&actions),
        vec![kept],
        "ready still seeks to the kept position: {actions:?}"
    );
    assert_seeks_then_plays(&actions);
}

#[test]
fn a_first_open_has_no_kept_position_and_does_not_seek() {
    // Ready before any picture.
    let mut playback = Playback::new(clip_settings());
    let generation = playback.generation();
    let actions = playback.opened(generation, 4.0);
    assert!(seeks(&actions).is_empty(), "{actions:?}");
    assert!(actions.contains(&DecoderAction::Play), "{actions:?}");

    // Its first picture before ready, as a reopened decoder's can be.
    let mut playback = Playback::new(clip_settings());
    let generation = playback.generation();
    assert!(
        playback.accept_frame(generation, 0.0),
        "a first open shows its first picture before ready"
    );
    let actions = playback.opened(generation, 4.0);
    assert!(seeks(&actions).is_empty(), "{actions:?}");
    assert!(actions.contains(&DecoderAction::Play), "{actions:?}");
}
