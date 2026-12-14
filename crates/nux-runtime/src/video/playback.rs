//! Host-independent playback intent and decoder-generation ownership.
//!
//! Hosts execute returned actions in order and report observations with the
//! generation they belong to. A suspended scene never asks a decoder to play.
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SuspensionReason {
    Hidden = 1,
    Background = 2,
    Interruption = 4,
    Resources = 8,
}

/// Audio session / audio focus policy for audible video playback (`Video.audioPolicy`, key `60010`).
///
/// Wire integer mapping:
/// - `0`: `"ambient"` (default) — mixes with other client audio and obeys the iOS silent switch
///   (`AVAudioSessionCategoryAmbient`; Android requests no audio focus).
/// - `1`: legacy `"mix"` — mixes with other client audio (non-interrupting; Android requests no audio focus).
/// - `2`: `"duck"` — ducks other client audio and ignores the iOS silent switch
///   (`AVAudioSessionCategoryPlayback` + `[.mixWithOthers, .duckOthers]`; Android `AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK`).
/// - `3`: `"exclusive"` — interrupts other client audio and ignores the iOS silent switch
///   (`AVAudioSessionCategoryPlayback` with empty options; Android `AUDIOFOCUS_GAIN_TRANSIENT`).
///
/// Muted videos (or `volume == 0.0`) always resolve to non-interrupting `AudioPolicy::Ambient` (`0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u32)]
pub enum AudioPolicy {
    #[default]
    Ambient = 0,
    Mix = 1,
    Duck = 2,
    Exclusive = 3,
}
impl AudioPolicy {
    /// Legacy alias for `AudioPolicy::Ambient` (`0`).
    #[allow(non_upper_case_globals)]
    pub const Automatic: Self = Self::Ambient;

    pub fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Ambient),
            1 => Some(Self::Mix),
            2 => Some(Self::Duck),
            3 => Some(Self::Exclusive),
            _ => None,
        }
    }

    pub fn is_interrupting(self) -> bool {
        matches!(self, Self::Duck | Self::Exclusive)
    }
}

/// Bitmask flags for opt-in media event observation (`Playback::set_media_event_mask`).
pub const MEDIA_EVENT_ENDED: u32 = 1 << 0;
pub const MEDIA_EVENT_PAUSE: u32 = 1 << 1;
pub const MEDIA_EVENT_PLAYING: u32 = 1 << 2;
pub const MEDIA_EVENT_TIMEUPDATE: u32 = 1 << 3;
pub const MEDIA_EVENT_DURATIONCHANGE: u32 = 1 << 4;
pub const MEDIA_EVENT_ALL: u32 = MEDIA_EVENT_ENDED
    | MEDIA_EVENT_PAUSE
    | MEDIA_EVENT_PLAYING
    | MEDIA_EVENT_TIMEUPDATE
    | MEDIA_EVENT_DURATIONCHANGE;
/// Minimum interval in seconds between throttled `timeupdate` notifications (~4 Hz).
pub const TIMEUPDATE_INTERVAL_SECONDS: f64 = 0.25;

/// Opt-in media event emitted when the matching `MEDIA_EVENT_*` bit is armed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MediaEvent {
    Ended,
    Pause,
    Playing,
    TimeUpdate(f64),
    DurationChange(f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlaybackSettings {
    pub autoplay: bool,
    pub looping: bool,
    pub loop_start: f64,
    /// Zero selects the source duration. Explicit ends are exclusive.
    pub loop_end: f64,
    pub muted: bool,
    pub volume: f32,
    pub rate: f32,
    pub priority: u32,
    pub audio_policy: u32,
    pub readiness: u32,
    pub reentry: u32,
}
impl Default for PlaybackSettings {
    fn default() -> Self {
        Self {
            autoplay: false,
            looping: false,
            loop_start: 0.0,
            loop_end: 0.0,
            muted: false,
            volume: 1.0,
            rate: 1.0,
            priority: 0,
            audio_policy: 0,
            readiness: 0,
            reentry: 0,
        }
    }
}
impl PlaybackSettings {
    pub fn valid(self) -> bool {
        valid_loop_range(self.loop_start, self.loop_end)
            && self.volume.is_finite()
            && (0.0..=1.0).contains(&self.volume)
            && self.rate.is_finite()
            && self.rate > 0.0
            && self.audio_policy <= 3
            && self.readiness <= 1
            && self.reentry <= 2
    }

    /// Effective audio policy for host audio focus / category negotiation.
    /// Muted videos (or `volume <= 0.0`) never request interrupting audio focus
    /// and always resolve to `AudioPolicy::Ambient` (`0`).
    pub fn effective_audio_policy(self) -> AudioPolicy {
        if self.muted || self.volume <= 0.0 {
            return AudioPolicy::Ambient;
        }
        AudioPolicy::from_u32(self.audio_policy).unwrap_or(AudioPolicy::Ambient)
    }
}
fn valid_loop_range(start: f64, end: f64) -> bool {
    start.is_finite() && start >= 0.0 && end.is_finite() && (end == 0.0 || end > start)
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PlaybackState {
    Opening,
    Ready,
    Playing,
    Paused,
    Seeking,
    Buffering,
    Ended,
    Failed,
    Disposed,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    Play,
    Pause,
    Seek(f64),
    Rate(f32),
    Volume(f32),
    Mute(bool),
    Loop(bool),
    LoopRange {
        start: f64,
        end: f64,
    },
    Suspend(bool),
    SuspendReason {
        reason: SuspensionReason,
        suspended: bool,
    },
    Reenter,
    Dispose,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DecoderAction {
    Play,
    Pause,
    Seek { seconds: f64, generation: u64 },
    Rate(f32),
    Volume(f32),
    Dispose,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlaybackEvent {
    State(PlaybackState),
    FirstFrame,
    Looped,
    PlayBlocked,
    ResourceLimited(bool),
    Error,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackError {
    InvalidValue,
    Failed,
    Disposed,
    QueueFull,
}

#[derive(Debug)]
pub struct Playback {
    property_changes: u16,
    settings: PlaybackSettings,
    state: PlaybackState,
    wants_play: bool,
    suspension_reasons: u8,
    ready: bool,
    /// From a reclaim until the replacement decoder's ready observation. The
    /// replacement starts at time 0, away from the position the video kept,
    /// so its pictures are refused until ready seeks it there.
    reopening: bool,
    generation: u64,
    /// Monotonic revision incremented whenever an open decoder must be torn
    /// down (`replace_source` or `reclaim_decoder`), never on ordinary seeks
    /// or loop wraps.
    decoder_generation: u64,
    /// Monotonic revision incremented only when the media source itself is
    /// replaced (`replace_source`), never on ordinary seeks, loop wraps, or
    /// decoder reclaims.
    source_generation: u64,
    position: f64,
    duration: Option<f64>,
    first_frame: bool,
    /// True once playback or a seek has begun for the current source generation.
    playback_or_seek_started: bool,
    /// True when playback was explicitly paused via `Command::Pause` (distinct
    /// from reaching `Ended` on an autoplay clip).
    explicitly_paused: bool,
    media_event_mask: u32,
    last_timeupdate_monotonic: Option<f64>,
    last_timeupdate_position: Option<f64>,
    commands: VecDeque<Command>,
    pending_actions: Vec<DecoderAction>,
    events: VecDeque<PlaybackEvent>,
    media_events: VecDeque<MediaEvent>,
}
impl Default for Playback {
    fn default() -> Self {
        Self::new(PlaybackSettings::default())
    }
}
impl Playback {
    fn track_properties<R>(&mut self, operation: impl FnOnce(&mut Self) -> R) -> R {
        let before = self.property_values();
        let clock_source = (self.generation(), self.has_pending_seek());
        let pending = self.property_changes;
        let result = operation(self);
        self.property_changes |= pending | before.changed(self.property_values());
        // Changing generations or seek intent changes whether Video exposes its
        // media clock, even when the frame-backed position stays the same.
        if clock_source != (self.generation(), self.has_pending_seek()) {
            self.mark_position_changed();
        }
        result
    }
    pub(crate) fn property_commands(&self) -> impl Iterator<Item = &Command> {
        self.commands.iter()
    }
    pub(crate) fn has_pending_seek(&self) -> bool {
        self.commands.iter().any(|command| {
            matches!(
                command,
                Command::Seek(_) | Command::Reenter | Command::Dispose
            )
        })
    }
    pub(crate) fn take_property_changes(&mut self) -> u16 {
        std::mem::take(&mut self.property_changes)
    }
    pub(crate) fn clear_property_change(&mut self, key: u16) {
        if let Some(index) = super::properties::KEYS.iter().position(|k| *k == key) {
            self.property_changes &= !(1 << index);
        }
    }
    pub(crate) fn mark_position_changed(&mut self) {
        self.property_changes |= 1 << 7;
    }
    pub fn write_property(&mut self, value: super::properties::Write) -> Result<(), PlaybackError> {
        self.enqueue(value.command(self)?)
    }
    pub fn new(settings: PlaybackSettings) -> Self {
        Self {
            property_changes: 0,
            settings,
            state: if settings.valid() {
                PlaybackState::Opening
            } else {
                PlaybackState::Failed
            },
            wants_play: settings.autoplay,
            suspension_reasons: 0,
            ready: false,
            reopening: false,
            generation: 0,
            decoder_generation: 0,
            source_generation: 0,
            position: 0.0,
            duration: None,
            first_frame: false,
            playback_or_seek_started: false,
            explicitly_paused: false,
            media_event_mask: 0,
            last_timeupdate_monotonic: None,
            last_timeupdate_position: None,
            commands: VecDeque::new(),
            pending_actions: Vec::new(),
            events: VecDeque::new(),
            media_events: VecDeque::new(),
        }
    }
    pub(crate) fn configure_starting_settings(&mut self, mut settings: PlaybackSettings) {
        settings.volume = if settings.volume.is_finite() {
            settings.volume.clamp(0.0, 1.0)
        } else {
            self.settings.volume
        };
        settings.rate = if settings.rate.is_finite() {
            settings.rate.clamp(0.25, 4.0)
        } else {
            self.settings.rate
        };
        self.settings = settings;
        self.wants_play = settings.autoplay;
        self.state = if settings.valid() {
            PlaybackState::Opening
        } else {
            PlaybackState::Failed
        };
    }
    pub(crate) fn clone_definition(&self) -> Self {
        let mut playback = Self::new(self.settings);
        playback.commands = self.commands.clone();
        playback
    }
    /// Begin a new source occurrence. The host must close the previous decoder
    /// and open the replacement using the returned generation. Lifecycle vetoes
    /// survive replacement; old queued commands/events and frame clocks do not.
    pub fn replace_source(&mut self, settings: PlaybackSettings) -> Result<u64, PlaybackError> {
        self.track_properties(|playback| playback.replace_source_inner(settings))
    }
    fn replace_source_inner(&mut self, settings: PlaybackSettings) -> Result<u64, PlaybackError> {
        let generation = self.validate_source_replacement(settings)?;
        let decoder_generation = self
            .decoder_generation
            .checked_add(1)
            .ok_or(PlaybackError::InvalidValue)?;
        let source_generation = self
            .source_generation
            .checked_add(1)
            .ok_or(PlaybackError::InvalidValue)?;
        let suspension_reasons = self.suspension_reasons;
        let media_event_mask = self.media_event_mask;
        let had_duration = self.duration.is_some();
        *self = Self::new(settings);
        self.generation = generation;
        self.decoder_generation = decoder_generation;
        self.source_generation = source_generation;
        self.suspension_reasons = suspension_reasons;
        self.media_event_mask = media_event_mask;
        self.emit(PlaybackEvent::State(PlaybackState::Opening));
        if had_duration && (self.media_event_mask & MEDIA_EVENT_DURATIONCHANGE != 0) {
            self.emit_media_event(MediaEvent::DurationChange(0.0));
        }
        Ok(generation)
    }

    /// Replace the media source while preserving active reactive playback
    /// properties (`paused`, `muted`, `loop`, `volume`, `rate`, `loop_start`,
    /// `loop_end`, `audio_policy`), including any queued property writes not yet
    /// drained to the old decoder. Position resets to `0.0`, duration clears
    /// until new metadata arrives, and lifecycle suspensions plus media event
    /// subscriptions survive replacement.
    pub fn replace_source_preserving_intent(&mut self) -> Result<u64, PlaybackError> {
        self.track_properties(|playback| playback.replace_source_preserving_intent_inner())
    }

    fn replace_source_preserving_intent_inner(&mut self) -> Result<u64, PlaybackError> {
        let values = self.property_values();
        let mut settings = self.settings;
        settings.looping = values.0[0] != 0.0;
        settings.muted = values.0[1] != 0.0;
        settings.volume = (values.0[2] as f32).clamp(0.0, 1.0);
        settings.rate = (values.0[3] as f32).clamp(0.25, 4.0);
        settings.loop_start = values.0[4];
        settings.loop_end = values.0[5];
        let mut explicitly_paused = self.explicitly_paused;
        let mut has_queued_play_or_pause = false;
        for command in &self.commands {
            match command {
                Command::Play => {
                    explicitly_paused = false;
                    has_queued_play_or_pause = true;
                }
                Command::Pause => {
                    explicitly_paused = true;
                    has_queued_play_or_pause = true;
                }
                _ => {}
            }
        }
        let queued_paused = values.0[6] != 0.0;
        let wants_play = if !has_queued_play_or_pause
            && self.state == PlaybackState::Ended
            && !explicitly_paused
            && settings.autoplay
        {
            true
        } else {
            !queued_paused
        };
        let generation = self.replace_source_inner(settings)?;
        self.wants_play = wants_play;
        self.explicitly_paused = explicitly_paused;
        Ok(generation)
    }
    /// Validate a replacement before a host closes its current decoder.
    /// The returned generation is only committed by replace_source.
    pub fn validate_source_replacement(
        &self,
        settings: PlaybackSettings,
    ) -> Result<u64, PlaybackError> {
        if self.state == PlaybackState::Disposed {
            return Err(PlaybackError::Disposed);
        }
        if !settings.valid() {
            return Err(PlaybackError::InvalidValue);
        }
        self.decoder_generation
            .checked_add(1)
            .ok_or(PlaybackError::InvalidValue)?;
        self.source_generation
            .checked_add(1)
            .ok_or(PlaybackError::InvalidValue)?;
        self.generation
            .checked_add(1)
            .ok_or(PlaybackError::InvalidValue)
    }
    /// Reclaim a decoder without replacing its source or losing authored intent.
    /// The next decoder must open with this generation. Its ready observation
    /// restores the retained position before issuing play. Its pictures before
    /// that ready are refused, so none can replace the retained position. A
    /// first open retains no position and accepts pictures before ready.
    pub fn reclaim_decoder(&mut self) -> Result<u64, PlaybackError> {
        self.track_properties(|playback| playback.reclaim_decoder_inner())
    }
    fn reclaim_decoder_inner(&mut self) -> Result<u64, PlaybackError> {
        if matches!(self.state, PlaybackState::Disposed | PlaybackState::Failed) {
            return Err(if self.state == PlaybackState::Disposed {
                PlaybackError::Disposed
            } else {
                PlaybackError::Failed
            });
        }
        let next_generation = self
            .generation
            .checked_add(1)
            .ok_or(PlaybackError::InvalidValue)?;
        let next_decoder_generation = self
            .decoder_generation
            .checked_add(1)
            .ok_or(PlaybackError::InvalidValue)?;
        self.generation = next_generation;
        self.decoder_generation = next_decoder_generation;
        self.ready = false;
        self.reopening = true;
        self.pending_actions.clear();
        self.first_frame = false;
        self.transition(PlaybackState::Opening);
        Ok(self.generation)
    }
    pub fn settings(&self) -> PlaybackSettings {
        self.settings
    }
    pub fn state(&self) -> PlaybackState {
        self.state
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    /// Monotonic counter incremented on `replace_source` and `reclaim_decoder`,
    /// never on ordinary seeks or loop wraps.
    pub fn decoder_generation(&self) -> u64 {
        self.decoder_generation
    }
    /// Monotonic counter incremented only when the occurrence's media source
    /// is replaced (`replace_source`), never on seeks, loops, or reclaims.
    pub fn source_generation(&self) -> u64 {
        self.source_generation
    }
    pub fn position(&self) -> f64 {
        self.position
    }
    /// Duration reported by the current source's decoder, in seconds.
    /// Unknown until metadata arrives; source replacement clears this value.
    pub fn duration(&self) -> Option<f64> {
        self.duration
    }
    pub fn wants_play(&self) -> bool {
        self.wants_play
    }
    pub fn effective_audio_policy(&self) -> AudioPolicy {
        let values = self.property_values();
        let muted = values.0[1] != 0.0;
        let volume = values.0[2] as f32;
        if muted || volume <= 0.0 {
            return AudioPolicy::Ambient;
        }
        AudioPolicy::from_u32(self.settings.audio_policy).unwrap_or(AudioPolicy::Ambient)
    }
    pub fn playback_or_seek_started(&self) -> bool {
        self.playback_or_seek_started
    }
    pub fn media_event_mask(&self) -> u32 {
        self.media_event_mask
    }
    pub fn set_media_event_mask(&mut self, mask: u32) -> Result<(), PlaybackError> {
        if mask & !MEDIA_EVENT_ALL != 0 {
            return Err(PlaybackError::InvalidValue);
        }
        let was_timeupdate = self.media_event_mask & MEDIA_EVENT_TIMEUPDATE != 0;
        let now_timeupdate = mask & MEDIA_EVENT_TIMEUPDATE != 0;
        self.media_event_mask = mask;
        if was_timeupdate && !now_timeupdate {
            self.last_timeupdate_monotonic = None;
            self.last_timeupdate_position = None;
        }
        self.media_events.retain(|event| {
            let bit = match event {
                MediaEvent::Ended => MEDIA_EVENT_ENDED,
                MediaEvent::Pause => MEDIA_EVENT_PAUSE,
                MediaEvent::Playing => MEDIA_EVENT_PLAYING,
                MediaEvent::TimeUpdate(_) => MEDIA_EVENT_TIMEUPDATE,
                MediaEvent::DurationChange(_) => MEDIA_EVENT_DURATIONCHANGE,
            };
            mask & bit != 0
        });
        Ok(())
    }
    pub fn pop_event(&mut self) -> Option<PlaybackEvent> {
        self.events.pop_front()
    }
    pub fn pop_media_event(&mut self) -> Option<MediaEvent> {
        self.media_events.pop_front()
    }
    /// Report a media-clock sample for throttled `timeupdate` (~4 Hz / 250 ms).
    /// No-op when `MEDIA_EVENT_TIMEUPDATE` is not armed.
    pub fn observe_timeupdate(
        &mut self,
        monotonic_seconds: f64,
        position_seconds: f64,
        playing: bool,
    ) {
        if self.media_event_mask & MEDIA_EVENT_TIMEUPDATE == 0
            || !monotonic_seconds.is_finite()
            || !position_seconds.is_finite()
            || position_seconds < 0.0
            || matches!(self.state, PlaybackState::Disposed | PlaybackState::Failed)
        {
            return;
        }
        let position = self
            .duration
            .map_or(position_seconds, |d| position_seconds.min(d));
        let should_emit = match self.last_timeupdate_monotonic {
            None => true,
            Some(last_t) => {
                let elapsed = monotonic_seconds - last_t;
                let position_changed = self.last_timeupdate_position != Some(position);
                if elapsed < 0.0 {
                    position_changed
                } else {
                    elapsed >= TIMEUPDATE_INTERVAL_SECONDS && (playing || position_changed)
                }
            }
        };
        if should_emit {
            self.last_timeupdate_monotonic = Some(monotonic_seconds);
            self.last_timeupdate_position = Some(position);
            self.emit_media_event(MediaEvent::TimeUpdate(position));
        }
    }
    fn emit_media_event(&mut self, event: MediaEvent) {
        if self.media_events.len() == 256 {
            self.media_events.pop_front();
        }
        self.media_events.push_back(event);
    }
    pub fn enqueue(&mut self, command: Command) -> Result<(), PlaybackError> {
        self.track_properties(|playback| playback.enqueue_inner(command))
    }
    fn enqueue_inner(&mut self, command: Command) -> Result<(), PlaybackError> {
        self.can_enqueue(command)?;
        self.commands.push_back(command);
        Ok(())
    }
    /// Preflight for an atomic authored group command on the owning thread.
    /// This does not reserve capacity; callers must not run callbacks between
    /// validation and enqueueing the same command to the validated occurrences.
    pub fn can_enqueue(&self, command: Command) -> Result<(), PlaybackError> {
        if self.state == PlaybackState::Disposed {
            return Err(PlaybackError::Disposed);
        }
        if self.state == PlaybackState::Failed && command != Command::Dispose {
            return Err(PlaybackError::Failed);
        }
        let valid = match command {
            Command::LoopRange { start, end } => {
                valid_loop_range(start, end)
                    && self.duration.is_none_or(|duration| start < duration)
            }
            Command::Loop(true) => self
                .duration
                .is_none_or(|duration| self.property_values().0[4] < duration),
            Command::Seek(t) => t.is_finite() && t >= 0.0,
            Command::Rate(r) => r.is_finite() && r > 0.0,
            Command::Volume(v) => v.is_finite() && (0.0..=1.0).contains(&v),
            _ => true,
        };
        if !valid {
            return Err(PlaybackError::InvalidValue);
        }
        if self.commands.len() >= 256 {
            return Err(PlaybackError::QueueFull);
        }
        Ok(())
    }
    fn emit(&mut self, event: PlaybackEvent) {
        if self.events.len() == 256 {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }
    fn transition(&mut self, state: PlaybackState) {
        if self.state != state {
            self.state = state;
            self.emit(PlaybackEvent::State(state));
            match state {
                PlaybackState::Ended => {
                    if self.media_event_mask & MEDIA_EVENT_TIMEUPDATE != 0 {
                        let end_pos = self.duration.unwrap_or(self.position);
                        if self.last_timeupdate_position != Some(end_pos) {
                            self.last_timeupdate_position = Some(end_pos);
                            self.emit_media_event(MediaEvent::TimeUpdate(end_pos));
                        }
                    }
                    if self.media_event_mask & MEDIA_EVENT_ENDED != 0 {
                        self.emit_media_event(MediaEvent::Ended);
                    }
                }
                PlaybackState::Paused => {
                    if self.media_event_mask & MEDIA_EVENT_PAUSE != 0 {
                        self.emit_media_event(MediaEvent::Pause);
                    }
                }
                PlaybackState::Playing => {
                    if self.media_event_mask & MEDIA_EVENT_PLAYING != 0 {
                        self.emit_media_event(MediaEvent::Playing);
                    }
                }
                _ => {}
            }
        }
    }
    fn seek(&mut self, seconds: f64, actions: &mut Vec<DecoderAction>) {
        self.generation = self.generation.wrapping_add(1);
        self.playback_or_seek_started = true;
        self.position = self.duration.map_or(seconds, |d| seconds.min(d));
        if self.loop_enabled()
            && (self.position < self.settings.loop_start
                || self.loop_end().is_some_and(|end| self.position >= end))
        {
            self.position = self.settings.loop_start;
        }
        self.transition(PlaybackState::Seeking);
        actions.push(DecoderAction::Seek {
            seconds: self.position,
            generation: self.generation,
        });
    }
    pub fn is_suspended(&self, reason: SuspensionReason) -> bool {
        self.suspension_reasons & reason as u8 != 0
    }
    fn set_suspension(&mut self, reason: SuspensionReason, suspended: bool) {
        let changed = self.is_suspended(reason) != suspended;
        if suspended {
            self.suspension_reasons |= reason as u8;
        } else {
            self.suspension_reasons &= !(reason as u8);
        }
        if changed && reason == SuspensionReason::Resources {
            self.emit(PlaybackEvent::ResourceLimited(suspended));
        }
    }
    /// Lifecycle observations cannot be dropped because an authored command
    /// queue is full. Independent reasons prevent one owner resuming another.
    pub fn update_suspension(
        &mut self,
        reason: SuspensionReason,
        suspended: bool,
    ) -> Vec<DecoderAction> {
        self.track_properties(|playback| playback.update_suspension_inner(reason, suspended))
    }
    fn update_suspension_inner(
        &mut self,
        reason: SuspensionReason,
        suspended: bool,
    ) -> Vec<DecoderAction> {
        let before = self.effective_play();
        self.set_suspension(reason, suspended);
        let after = self.effective_play();
        if before == after {
            return Vec::new();
        }
        if after {
            self.playback_or_seek_started = true;
        }
        if !after && !matches!(self.state, PlaybackState::Seeking | PlaybackState::Ended) {
            self.transition(PlaybackState::Paused);
        }
        vec![if after {
            DecoderAction::Play
        } else {
            DecoderAction::Pause
        }]
    }
    fn loop_enabled(&self) -> bool {
        self.settings.looping
    }
    fn loop_end(&self) -> Option<f64> {
        if self.settings.loop_end == 0.0 {
            self.duration
        } else {
            Some(self.duration.map_or(self.settings.loop_end, |duration| {
                duration.min(self.settings.loop_end)
            }))
        }
    }
    fn repair_loop_position(&mut self, actions: &mut Vec<DecoderAction>) {
        if self.loop_enabled()
            && (self.position < self.settings.loop_start
                || self.loop_end().is_some_and(|end| self.position >= end))
        {
            self.seek(self.settings.loop_start, actions);
        }
    }
    fn effective_play(&self) -> bool {
        self.wants_play && self.suspension_reasons == 0 && self.ready
    }
    /// Drain one ordered batch. Lifecycle state is applied before the final play
    /// action, so a play immediately followed by suspend cannot leak audio.
    pub fn drain_actions(&mut self) -> Vec<DecoderAction> {
        self.track_properties(|playback| playback.drain_actions_inner())
    }
    fn drain_actions_inner(&mut self) -> Vec<DecoderAction> {
        let mut actions = std::mem::take(&mut self.pending_actions);
        let before = self.effective_play();
        let mut retry_play = false;
        while let Some(command) = self.commands.pop_front() {
            match command {
                Command::Loop(enabled) => {
                    self.settings.looping = enabled;
                    self.repair_loop_position(&mut actions);
                }
                Command::LoopRange { start, end } => {
                    self.settings.loop_start = start;
                    self.settings.loop_end = end;
                    self.repair_loop_position(&mut actions);
                }
                Command::Play => {
                    retry_play = self.state != PlaybackState::Playing;
                    if self.state == PlaybackState::Ended {
                        self.seek(0.0, &mut actions);
                    }
                    self.wants_play = true;
                    self.explicitly_paused = false;
                }
                Command::Pause => {
                    self.wants_play = false;
                    self.explicitly_paused = true;
                }
                Command::Suspend(value) => self.set_suspension(SuspensionReason::Background, value),
                Command::SuspendReason { reason, suspended } => {
                    self.set_suspension(reason, suspended)
                }
                Command::Seek(seconds) => self.seek(seconds, &mut actions),
                Command::Rate(rate) => {
                    self.settings.rate = rate;
                    actions.push(DecoderAction::Rate(rate));
                }
                Command::Volume(volume) => {
                    self.settings.volume = volume;
                    actions.push(DecoderAction::Volume(if self.settings.muted {
                        0.0
                    } else {
                        volume
                    }));
                }
                Command::Mute(muted) => {
                    self.settings.muted = muted;
                    actions.push(DecoderAction::Volume(if muted {
                        0.0
                    } else {
                        self.settings.volume
                    }));
                }
                Command::Reenter => {
                    if self.settings.reentry == 0 {
                        self.seek(0.0, &mut actions);
                        self.wants_play = self.settings.autoplay;
                    }
                }
                Command::Dispose => {
                    self.generation = self.generation.wrapping_add(1);
                    self.ready = false;
                    self.wants_play = false;
                    self.commands.clear();
                    self.transition(PlaybackState::Disposed);
                    return vec![DecoderAction::Dispose];
                }
            }
        }
        let after = self.effective_play();
        if !after {
            actions.retain(|action| *action != DecoderAction::Play);
        }
        if before != after || (after && retry_play) {
            if after {
                self.playback_or_seek_started = true;
            }
            actions.push(if after {
                DecoderAction::Play
            } else {
                DecoderAction::Pause
            });
        }
        if self.ready && self.state != PlaybackState::Seeking && self.state != PlaybackState::Ended
        {
            // Playing is acknowledged by the decoder, not inferred from intent.
            if !after {
                self.transition(PlaybackState::Paused);
            }
        }
        actions
    }
    pub fn opened(&mut self, generation: u64, duration: f64) -> Vec<DecoderAction> {
        self.track_properties(|playback| playback.opened_inner(generation, duration))
    }
    fn opened_inner(&mut self, generation: u64, duration: f64) -> Vec<DecoderAction> {
        if generation != self.generation
            || self.ready
            || matches!(self.state, PlaybackState::Disposed | PlaybackState::Failed)
            || !duration.is_finite()
            || duration < 0.0
        {
            return Vec::new();
        }
        if self.loop_enabled() && self.settings.loop_start >= duration {
            self.failed(generation);
            return vec![DecoderAction::Dispose];
        }
        let duration_changed = self.duration != Some(duration);
        self.duration = Some(duration);
        if duration_changed && (self.media_event_mask & MEDIA_EVENT_DURATIONCHANGE != 0) {
            self.emit_media_event(MediaEvent::DurationChange(duration));
        }
        if self.loop_enabled() {
            self.position = self.position.max(self.settings.loop_start);
        }
        self.ready = true;
        self.reopening = false;
        self.transition(PlaybackState::Ready);
        let mut actions = vec![
            DecoderAction::Rate(self.settings.rate),
            DecoderAction::Volume(if self.settings.muted {
                0.0
            } else {
                self.settings.volume
            }),
        ];
        if self.position > 0.0 {
            self.position = self.position.min(duration);
            self.playback_or_seek_started = true;
            actions.push(DecoderAction::Seek {
                seconds: self.position,
                generation: self.generation,
            });
        }
        if self.effective_play() {
            self.playback_or_seek_started = true;
            actions.push(DecoderAction::Play);
        }
        actions
    }
    pub fn observed_playing(&mut self, generation: u64) {
        self.track_properties(|playback| playback.observed_playing_inner(generation))
    }
    fn observed_playing_inner(&mut self, generation: u64) {
        if generation == self.generation && self.effective_play() {
            self.playback_or_seek_started = true;
            self.transition(PlaybackState::Playing);
        }
    }
    pub fn can_accept_frame(&self, generation: u64, pts: f64) -> bool {
        if generation != self.generation
            || !pts.is_finite()
            || pts < 0.0
            || matches!(self.state, PlaybackState::Disposed | PlaybackState::Failed)
            || self.reopening
        {
            return false;
        }
        if self.loop_enabled() {
            if pts < self.settings.loop_start {
                return false;
            }
            if self.loop_end().is_some_and(|end| pts >= end) {
                return false;
            }
        }
        true
    }
    pub fn accept_frame(&mut self, generation: u64, pts: f64) -> bool {
        self.track_properties(|playback| playback.accept_frame_inner(generation, pts))
    }
    fn accept_frame_inner(&mut self, generation: u64, pts: f64) -> bool {
        if generation != self.generation
            || !pts.is_finite()
            || pts < 0.0
            || matches!(self.state, PlaybackState::Disposed | PlaybackState::Failed)
        {
            return false;
        }
        // A reclaimed video's replacement decoder is still at time 0, not at
        // the kept position, until its ready observation seeks it there.
        if self.reopening {
            return false;
        }
        if self.loop_enabled() {
            if pts < self.settings.loop_start {
                return false;
            }
            if self.loop_end().is_some_and(|end| pts >= end) {
                if self.effective_play() {
                    let actions = self.ended(generation);
                    self.pending_actions = actions;
                }
                return false;
            }
        }
        self.position = pts;
        if !self.first_frame {
            self.first_frame = true;
            self.emit(PlaybackEvent::FirstFrame);
        }
        if self.state == PlaybackState::Seeking {
            if self.media_event_mask & MEDIA_EVENT_TIMEUPDATE != 0
                && self.last_timeupdate_position != Some(pts)
            {
                self.last_timeupdate_position = Some(pts);
                self.emit_media_event(MediaEvent::TimeUpdate(pts));
            }
            self.transition(if self.effective_play() {
                PlaybackState::Playing
            } else {
                PlaybackState::Paused
            });
        }
        true
    }
    pub fn ended(&mut self, generation: u64) -> Vec<DecoderAction> {
        self.track_properties(|playback| playback.ended_inner(generation))
    }
    fn ended_inner(&mut self, generation: u64) -> Vec<DecoderAction> {
        if generation != self.generation
            || !self.ready
            || matches!(
                self.state,
                PlaybackState::Ended | PlaybackState::Disposed | PlaybackState::Failed
            )
        {
            return Vec::new();
        }
        if self.loop_enabled() {
            let mut actions = Vec::new();
            self.seek(self.settings.loop_start, &mut actions);
            self.emit(PlaybackEvent::Looped);
            if self.effective_play() {
                actions.push(DecoderAction::Play);
            }
            actions
        } else {
            self.wants_play = false;
            self.transition(PlaybackState::Ended);
            vec![DecoderAction::Pause]
        }
    }
    pub fn observed_play_blocked(&mut self, generation: u64) {
        self.track_properties(|playback| playback.observed_play_blocked_inner(generation))
    }
    fn observed_play_blocked_inner(&mut self, generation: u64) {
        if generation == self.generation && self.effective_play() {
            self.wants_play = false;
            self.transition(PlaybackState::Paused);
            self.emit(PlaybackEvent::PlayBlocked);
        }
    }
    pub fn observed_buffering(&mut self, generation: u64) {
        self.track_properties(|playback| playback.observed_buffering_inner(generation))
    }
    fn observed_buffering_inner(&mut self, generation: u64) {
        if generation == self.generation
            && self.effective_play()
            && !matches!(
                self.state,
                PlaybackState::Disposed
                    | PlaybackState::Failed
                    | PlaybackState::Seeking
                    | PlaybackState::Ended
            )
        {
            self.transition(PlaybackState::Buffering);
        }
    }
    pub fn failed(&mut self, generation: u64) {
        self.track_properties(|playback| playback.failed_inner(generation))
    }
    fn failed_inner(&mut self, generation: u64) {
        if generation == self.generation
            && !matches!(self.state, PlaybackState::Disposed | PlaybackState::Failed)
        {
            self.ready = false;
            self.commands.clear();
            self.pending_actions.clear();
            self.transition(PlaybackState::Failed);
            self.emit(PlaybackEvent::Error);
        }
    }
}
