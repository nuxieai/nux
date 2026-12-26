//! Flat video playback & asset pool (`VideoTable`).
//!
//! Owns `Video` (60001) and `VideoAsset` (60000) state in contiguous tables:
//! - Playback clock, play/pause, seek generation, `[loopStart, loopEnd)` range,
//!   playback rate, volume/mute, readiness, audio policy, captions JSON, and
//!   `drawnByScript`.
//! - Host decoder action queue (`VideoDecoderAction`) & frame texture submission
//!   (`Rc<dyn RenderImage>` + poster fallback) ready to bind directly to
//!   `nux-video-host` with zero `CoreHandle` or `mechanical_port` dependency.
//! - Zero per-frame cost when `videos.is_empty()`.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use nux_kernels::css_layout::replaced::resolve_replaced_size;
use nux_kernels::math::mat2d::Mat2D;
use nux_render_api::{BlendMode, ImageSampler, RenderImage};
use taffy::LayoutInput;
use taffy::prelude::{Size, Style};

use crate::compact_map::{CompactStringU32Map, CompactU64HashMap};
use crate::id::{NodeIdx, VideoId};
use crate::media::{
    ImageFit, PROP_IMAGE_ASSET_ID, PROP_IMAGE_FIT, PROP_IMAGE_ORIGIN_X, PROP_IMAGE_ORIGIN_Y,
};
use crate::nxcb::BorrowedValue;
use crate::tree::{NodeFlags, TreeTable};

pub const TYPE_VIDEO_ASSET: u16 = 60000;
pub const TYPE_VIDEO: u16 = 60001;

pub const PROP_VIDEO_ASSET_SOURCE_KEY: u16 = 60000;
pub const PROP_VIDEO_ASSET_CONTENT_TYPE: u16 = 60001;
pub const PROP_VIDEO_ASSET_DURATION: u16 = 60002;

pub const PROP_VIDEO_AUTOPLAY: u16 = 60003;
pub const PROP_VIDEO_LOOP: u16 = 60004;
pub const PROP_VIDEO_MUTED: u16 = 60005;
pub const PROP_VIDEO_VOLUME: u16 = 60006;
pub const PROP_VIDEO_PLAYBACK_RATE: u16 = 60007;
pub const PROP_VIDEO_PRIORITY: u16 = 60008;
pub const PROP_VIDEO_POSTER_ASSET_ID: u16 = 60009;
pub const PROP_VIDEO_AUDIO_POLICY: u16 = 60010;
pub const PROP_VIDEO_READINESS: u16 = 60011;
pub const PROP_VIDEO_REENTRY: u16 = 60012;
pub const PROP_VIDEO_CAPTIONS: u16 = 60013;
pub const PROP_VIDEO_LOOP_START: u16 = 60014;
pub const PROP_VIDEO_LOOP_END: u16 = 60015;
pub const PROP_VIDEO_PAUSED: u16 = 60016;
pub const PROP_VIDEO_POSITION: u16 = 60017;
pub const PROP_VIDEO_DURATION: u16 = 60018;
pub const PROP_VIDEO_ENDED: u16 = 60019;
pub const PROP_VIDEO_STATE: u16 = 60020;
pub const PROP_VIDEO_DRAWN_BY_SCRIPT: u16 = 60021;

/// Playback state ordinal matching `defs/nuxie/video.json` (`state`, key 60020).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum VideoPlaybackState {
    Opening = 0,
    Ready = 1,
    Playing = 2,
    Paused = 3,
    Seeking = 4,
    Buffering = 5,
    Ended = 6,
    Failed = 7,
    Disposed = 8,
}

/// Host decoder action queued by [`VideoTable`] for platform decoders (`nux-video-host`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VideoDecoderAction {
    Play,
    Pause,
    Seek { seconds: f64, generation: u64 },
    Rate(f32),
    Volume(f32),
    Dispose,
}

/// Playback lifecycle event consumed by `nux_player_video_next_event`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineVideoEvent {
    State(VideoPlaybackState),
    FirstFrame,
    Looped,
    PlayBlocked,
    Error,
    ResourceLimited(bool),
}

/// Opt-in media event consumed by `nux_player_video_next_media_event`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EngineVideoMediaEvent {
    Ended,
    Pause,
    Playing,
    TimeUpdate(f64),
    DurationChange(f64),
}

/// Plain-text caption cue on `[start, end)` seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct EngineCaptionCue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

pub const VIDEO_MEDIA_EVENT_ENDED: u32 = 1 << 0;
pub const VIDEO_MEDIA_EVENT_PAUSE: u32 = 1 << 1;
pub const VIDEO_MEDIA_EVENT_PLAYING: u32 = 1 << 2;
pub const VIDEO_MEDIA_EVENT_TIMEUPDATE: u32 = 1 << 3;
pub const VIDEO_MEDIA_EVENT_DURATIONCHANGE: u32 = 1 << 4;
const VIDEO_MEDIA_EVENT_ALL: u32 = 0x1f;
const VIDEO_EVENT_QUEUE_CAP: usize = 64;

/// Registered `VideoAsset` metadata & optional embedded bytes.
#[derive(Clone, Debug)]
pub struct VideoAssetEntry {
    pub asset_id: u32,
    pub source_key: String,
    pub content_type: String,
    pub duration: f64,
    /// Declared intrinsic width in CSS pixels (used for aspect-ratio layout before first frame decode).
    pub width: f32,
    /// Declared intrinsic height in CSS pixels (used for aspect-ratio layout before first frame decode).
    pub height: f32,
    pub encoded_bytes: Option<Vec<u8>>,
}

/// Command queued by a Luau `Input<Video>` script onto its hidden [`VideoEntry`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScriptVideoCommand {
    Play,
    Pause,
    Seek(f64),
    SetRate(f32),
    SetVolume(f32),
    SetMuted(bool),
    SetLooping(bool),
    SetLoopRange { start: f64, end: f64 },
}

/// Shared state bridge backing a Luau `Input<Video>` userdata for a hidden [`VideoEntry`].
pub struct ScriptVideoBridge {
    pub alive: bool,
    pub duration: f64,
    pub position: f64,
    pub state: VideoPlaybackState,
    pub caption: String,
    pub is_resource_limited: bool,
    pub wants_play: bool,
    pub events: VecDeque<EngineVideoEvent>,
    pub frame_image: Option<Rc<dyn RenderImage>>,
    pub pending_commands: Vec<ScriptVideoCommand>,
}

impl Default for ScriptVideoBridge {
    fn default() -> Self {
        Self {
            alive: true,
            duration: 0.0,
            position: 0.0,
            state: VideoPlaybackState::Opening,
            caption: String::new(),
            is_resource_limited: false,
            wants_play: false,
            events: VecDeque::new(),
            frame_image: None,
            pending_commands: Vec::new(),
        }
    }
}

/// One live `Video` node entry in [`VideoTable`].
pub struct VideoEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub asset_id: u32,
    pub asset_name: Option<String>,
    pub poster_asset_id: u32,
    pub origin_x: f32,
    pub origin_y: f32,
    pub fit: ImageFit,
    pub sampler: ImageSampler,
    pub blend_mode: BlendMode,
    pub solved_width: f32,
    pub solved_height: f32,

    pub autoplay: u32,
    pub looping: bool,
    pub muted: bool,
    pub volume: f32,
    pub playback_rate: f32,
    pub priority: u32,
    pub audio_policy: u32,
    pub readiness: u32,
    pub reentry: u32,
    pub captions: String,
    pub loop_start: f64,
    pub loop_end: f64,
    pub paused: bool,
    pub position: f64,
    pub duration: f64,
    pub ended: bool,
    pub state: VideoPlaybackState,
    pub drawn_by_script: bool,

    pub seek_generation: u64,
    pub decoder_generation: u64,
    pub source_generation: u64,
    pub suspended: bool,
    pub suspension_mask: u32,
    pub playback_or_seek_started: bool,
    pub has_first_frame: bool,
    pub frame_pts: f64,
    pub frame_image: Option<Rc<dyn RenderImage>>,
    /// Monotonic counter incremented on every accepted host frame (even when the
    /// host recycles a ring of `RenderImage` textures with repeating identities).
    pub frame_revision: u64,
    pub pending_actions: Vec<VideoDecoderAction>,
    pub events: VecDeque<EngineVideoEvent>,
    pub media_event_mask: u32,
    pub media_events: VecDeque<EngineVideoMediaEvent>,
    pub last_timeupdate_sec: f64,
    pub caption_language: String,
    pub caption_cues: Vec<EngineCaptionCue>,
    pub script_bridge: Option<Rc<RefCell<ScriptVideoBridge>>>,
}

impl VideoEntry {
    fn new(node: NodeIdx) -> Self {
        Self {
            alive: true,
            node,
            asset_id: u32::MAX,
            asset_name: None,
            poster_asset_id: u32::MAX,
            origin_x: 0.5,
            origin_y: 0.5,
            fit: ImageFit::Contain,
            sampler: ImageSampler::default(),
            blend_mode: BlendMode::SrcOver,
            solved_width: 0.0,
            solved_height: 0.0,
            autoplay: 0,
            looping: false,
            muted: false,
            volume: 1.0,
            playback_rate: 1.0,
            priority: 0,
            audio_policy: 0,
            readiness: 0,
            reentry: 0,
            captions: String::new(),
            loop_start: 0.0,
            loop_end: 0.0,
            paused: true,
            position: 0.0,
            duration: 0.0,
            ended: false,
            state: VideoPlaybackState::Opening,
            drawn_by_script: false,
            seek_generation: 0,
            decoder_generation: 0,
            source_generation: 0,
            suspended: false,
            suspension_mask: 0,
            playback_or_seek_started: false,
            has_first_frame: false,
            frame_pts: 0.0,
            frame_image: None,
            frame_revision: 0,
            pending_actions: Vec::new(),
            events: VecDeque::new(),
            media_event_mask: 0,
            media_events: VecDeque::new(),
            last_timeupdate_sec: f64::NEG_INFINITY,
            caption_language: String::new(),
            caption_cues: Vec::new(),
            script_bridge: None,
        }
    }

    fn push_event(&mut self, event: EngineVideoEvent) {
        if self.events.len() >= VIDEO_EVENT_QUEUE_CAP {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    fn push_media_event(&mut self, bit: u32, event: EngineVideoMediaEvent) {
        if (self.media_event_mask & bit) == 0 {
            return;
        }
        if self.media_events.len() >= VIDEO_EVENT_QUEUE_CAP {
            self.media_events.pop_front();
        }
        self.media_events.push_back(event);
    }

    fn set_state(&mut self, next: VideoPlaybackState) {
        if self.state != next {
            self.state = next;
            self.push_event(EngineVideoEvent::State(next));
        }
    }

    #[inline]
    pub fn wants_play(&self) -> bool {
        self.asset_id != u32::MAX
            && !self.paused
            && !self.ended
            && !self.suspended
            && self.suspension_mask == 0
            && !matches!(
                self.state,
                VideoPlaybackState::Failed | VideoPlaybackState::Disposed
            )
    }

    #[inline]
    pub fn has_explicit_poster(&self) -> bool {
        self.poster_asset_id != u32::MAX
    }

    #[inline]
    pub fn holds_explicit_poster(&self) -> bool {
        self.has_explicit_poster() && self.paused && !self.playback_or_seek_started
    }

    #[inline]
    pub fn wants_paused_first_frame(&self) -> bool {
        self.asset_id != u32::MAX
            && !self.has_explicit_poster()
            && self.paused
            && !self.has_first_frame
    }

    #[inline]
    pub fn effective_volume(&self) -> f32 {
        if self.muted { 0.0 } else { self.volume }
    }

    #[inline]
    pub fn effective_audio_policy(&self) -> u32 {
        if self.muted || self.volume <= 0.0 {
            0
        } else {
            self.audio_policy
        }
    }
}

/// Statistics returned by [`VideoTable::advance`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoAdvanceStats {
    pub playing_videos: usize,
    pub owes_time: bool,
}

/// Flat pool of `Video` nodes and `VideoAsset` registrations.
pub struct VideoTable {
    assets: CompactU64HashMap<u32, VideoAssetEntry>,
    asset_names: CompactStringU32Map<u32>,
    posters: CompactU64HashMap<u32, Rc<dyn RenderImage>>,
    poster_names: CompactStringU32Map<u32>,
    videos: Vec<VideoEntry>,
    free_videos: Vec<VideoId>,
}

impl VideoTable {
    pub fn new() -> Self {
        Self {
            assets: CompactU64HashMap::new(),
            asset_names: CompactStringU32Map::new(),
            posters: CompactU64HashMap::new(),
            poster_names: CompactStringU32Map::new(),
            videos: Vec::new(),
            free_videos: Vec::new(),
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.videos.is_empty()
    }

    pub fn register_asset(&mut self, entry: VideoAssetEntry) {
        let id = entry.asset_id;
        let dur = entry.duration;
        let source_replaced = self.assets.get(&id).is_some_and(|prev| {
            prev.source_key != entry.source_key
                || prev.content_type != entry.content_type
                || prev.encoded_bytes != entry.encoded_bytes
        });
        self.assets.insert(id, entry);
        for v in &mut self.videos {
            if !v.alive || v.asset_id != id {
                continue;
            }
            if source_replaced {
                if v.playback_or_seek_started
                    || v.has_first_frame
                    || v.state != VideoPlaybackState::Opening
                {
                    v.pending_actions.push(VideoDecoderAction::Dispose);
                }
                v.position = 0.0;
                v.ended = false;
                v.frame_image = None;
                v.frame_pts = 0.0;
                v.playback_or_seek_started = false;
                v.has_first_frame = false;
                v.set_state(VideoPlaybackState::Opening);
                v.seek_generation = v.seek_generation.saturating_add(1);
                v.decoder_generation = v.decoder_generation.saturating_add(1);
                v.source_generation = v.source_generation.saturating_add(1);
                v.duration = if dur > 0.0 { dur } else { 0.0 };
                if v.duration > 0.0 {
                    v.push_media_event(
                        VIDEO_MEDIA_EVENT_DURATIONCHANGE,
                        EngineVideoMediaEvent::DurationChange(v.duration),
                    );
                }
            } else if v.duration <= 0.0 && dur > 0.0 {
                v.duration = dur;
            }
        }
    }

    pub fn register_named_asset(&mut self, name: impl Into<String>, entry: VideoAssetEntry) {
        let name = name.into();
        let id = entry.asset_id;
        let dur = entry.duration;
        let source_key = entry.source_key.clone();
        if !name.is_empty() {
            self.asset_names.insert(name.clone(), id);
        }
        if !source_key.is_empty() && source_key != name {
            self.asset_names.insert(source_key.clone(), id);
        }
        self.register_asset(entry);
        if !name.is_empty() || !source_key.is_empty() {
            for v in &mut self.videos {
                if !v.alive || v.asset_id != u32::MAX {
                    continue;
                }
                let matches_name =
                    !name.is_empty() && v.asset_name.as_deref() == Some(name.as_str());
                let matches_source =
                    !source_key.is_empty() && v.asset_name.as_deref() == Some(source_key.as_str());
                if matches_name || matches_source {
                    v.asset_id = id;
                    if v.duration <= 0.0 && dur > 0.0 {
                        v.duration = dur;
                        v.push_media_event(
                            VIDEO_MEDIA_EVENT_DURATIONCHANGE,
                            EngineVideoMediaEvent::DurationChange(v.duration),
                        );
                    }
                    if v.state != VideoPlaybackState::Opening && v.wants_play() {
                        v.pending_actions.push(VideoDecoderAction::Play);
                    }
                }
            }
        }
    }

    pub fn asset(&self, asset_id: u32) -> Option<&VideoAssetEntry> {
        self.assets.get(&asset_id)
    }

    /// Look up the monotonic frame revision for video `id`, distinguishing
    /// newly presented frames even when a hardware texture ring recycles
    /// `RenderImage::image_identity()`.
    #[inline]
    pub fn frame_revision(&self, id: VideoId) -> u64 {
        self.videos
            .get(id.as_usize())
            .filter(|v| v.alive)
            .map_or(0, |v| v.frame_revision)
    }

    /// Look up the current decoded frame (or poster) for a dedicated video
    /// playback instance `id` (for `ShaderInputVideo`).
    pub fn render_image_for_video(&self, id: VideoId) -> Option<&dyn RenderImage> {
        let v = self.videos.get(id.as_usize()).filter(|v| v.alive)?;
        if let Some(frame) = v.frame_image.as_ref() {
            return Some(frame.as_ref());
        }
        if v.poster_asset_id != u32::MAX
            && let Some(poster) = self.posters.get(&v.poster_asset_id)
        {
            return Some(poster.as_ref());
        }
        None
    }

    /// Look up the current decoded frame (or poster) for a numeric video `asset_id`
    /// (for `ShaderInputVideo`).
    pub fn render_image_by_asset_id(&self, asset_id: u32) -> Option<&dyn RenderImage> {
        for v in &self.videos {
            if v.alive && v.asset_id == asset_id {
                if let Some(frame) = v.frame_image.as_ref() {
                    return Some(frame.as_ref());
                }
                if v.poster_asset_id != u32::MAX
                    && let Some(poster) = self.posters.get(&v.poster_asset_id)
                {
                    return Some(poster.as_ref());
                }
            }
        }
        None
    }

    /// Look up the current decoded frame (or poster) for a named video asset
    /// (for `ShaderInputVideo`).
    pub fn render_image_by_name(&self, name: &str) -> Option<&dyn RenderImage> {
        let asset_id = self.asset_names.get(name)?;
        self.render_image_by_asset_id(asset_id)
    }

    /// Iterate over all live `(VideoId, &VideoEntry)` slots in flat table order.
    pub fn live_videos(&self) -> impl Iterator<Item = (VideoId, &VideoEntry)> {
        self.videos
            .iter()
            .enumerate()
            .filter(|(_, v)| v.alive)
            .map(|(i, v)| (VideoId(i as u32), v))
    }

    pub fn register_poster(&mut self, poster_asset_id: u32, image: Rc<dyn RenderImage>) {
        self.posters.insert(poster_asset_id, image);
    }

    pub fn register_named_poster(
        &mut self,
        poster_asset_id: u32,
        name: impl Into<String>,
        image: Rc<dyn RenderImage>,
    ) {
        self.posters.insert(poster_asset_id, image);
        self.poster_names.insert(name.into(), poster_asset_id);
    }

    pub fn alloc_video(&mut self, node: NodeIdx) -> VideoId {
        let mut entry = VideoEntry::new(node);
        if let Some(reused) = self.free_videos.pop() {
            if let Some(slot) = self.videos.get_mut(reused.as_usize()) {
                // Preserve monotonically increasing generations across slot reuse so
                // late host decoder frames from a retired video cannot match the new slot.
                entry.seek_generation = slot.seek_generation.saturating_add(1);
                entry.decoder_generation = slot.decoder_generation.saturating_add(1);
                entry.source_generation = slot.source_generation.saturating_add(1);
                *slot = entry;
            }
            reused
        } else {
            let id = VideoId(self.videos.len() as u32);
            self.videos.push(entry);
            id
        }
    }

    /// Configures a dedicated [`VideoEntry`] backing a `ShaderInputVideo` slot
    /// for silent auto-playing loop playback so shader-only videos tick and
    /// upload frames while their owning shader element is visible.
    pub fn configure_shader_input_video(&mut self, id: VideoId) {
        if let Some(v) = self.video_mut(id) {
            v.autoplay = 1;
            v.looping = true;
            v.muted = true;
            v.paused = false;
            v.playback_or_seek_started = true;
            v.state = VideoPlaybackState::Ready;
        }
    }

    pub fn retire_video(&mut self, id: VideoId) {
        if let Some(v) = self.videos.get_mut(id.as_usize())
            && v.alive
        {
            v.alive = false;
            v.state = VideoPlaybackState::Disposed;
            v.frame_image = None;
            v.pending_actions.clear();
            v.pending_actions.push(VideoDecoderAction::Dispose);
            if let Some(bridge) = v.script_bridge.take() {
                let mut b = bridge.borrow_mut();
                b.alive = false;
                b.state = VideoPlaybackState::Disposed;
                b.frame_image = None;
                b.wants_play = false;
            }
            self.free_videos.push(id);
        }
    }

    /// Ensure `id` has a shared [`ScriptVideoBridge`] for Luau `Input<Video>` scripts.
    pub fn ensure_script_bridge(&mut self, id: VideoId) -> Option<Rc<RefCell<ScriptVideoBridge>>> {
        let poster = self.video(id).and_then(|v| {
            if v.poster_asset_id != u32::MAX {
                self.posters.get(&v.poster_asset_id).cloned()
            } else {
                None
            }
        });
        let v = self.video_mut(id)?;
        let bridge = v
            .script_bridge
            .get_or_insert_with(|| Rc::new(RefCell::new(ScriptVideoBridge::default())))
            .clone();
        Self::sync_entry_to_bridge(v, &bridge, poster);
        Some(bridge)
    }

    fn sync_entry_to_bridge(
        v: &VideoEntry,
        bridge: &Rc<RefCell<ScriptVideoBridge>>,
        poster: Option<Rc<dyn RenderImage>>,
    ) {
        let mut b = bridge.borrow_mut();
        b.alive = v.alive;
        b.duration = v.duration;
        b.position = v.position;
        b.state = v.state;
        b.is_resource_limited = (v.suspension_mask & 8) != 0;
        b.wants_play = v.wants_play();
        b.frame_image = if v.holds_explicit_poster() && poster.is_some() {
            poster
        } else if let Some(frame) = v.frame_image.as_ref() {
            Some(Rc::clone(frame))
        } else {
            poster
        };
    }

    /// Apply any commands queued by Luau `Input<Video>` scripts onto their hidden [`VideoEntry`]s
    /// and refresh each bridge's snapshot.
    pub fn flush_script_video_commands(&mut self) -> bool {
        let mut flushed_any = false;
        let ids: Vec<VideoId> = self
            .videos
            .iter()
            .enumerate()
            .filter_map(|(i, v)| {
                (v.alive && v.script_bridge.is_some()).then_some(VideoId(i as u32))
            })
            .collect();
        for id in ids {
            let Some(bridge) = self.video(id).and_then(|v| v.script_bridge.clone()) else {
                continue;
            };
            let cmds: Vec<ScriptVideoCommand> = {
                let mut b = bridge.borrow_mut();
                std::mem::take(&mut b.pending_commands)
            };
            if !cmds.is_empty() {
                flushed_any = true;
            }
            for cmd in cmds {
                match cmd {
                    ScriptVideoCommand::Play => {
                        self.set_video_property(id, PROP_VIDEO_PAUSED, BorrowedValue::Bool(false));
                    }
                    ScriptVideoCommand::Pause => {
                        self.set_video_property(id, PROP_VIDEO_PAUSED, BorrowedValue::Bool(true));
                    }
                    ScriptVideoCommand::Seek(sec) => {
                        self.set_video_property(
                            id,
                            PROP_VIDEO_POSITION,
                            BorrowedValue::Number(sec as f32),
                        );
                    }
                    ScriptVideoCommand::SetRate(rate) => {
                        self.set_video_property(
                            id,
                            PROP_VIDEO_PLAYBACK_RATE,
                            BorrowedValue::Number(rate),
                        );
                    }
                    ScriptVideoCommand::SetVolume(vol) => {
                        self.set_video_property(id, PROP_VIDEO_VOLUME, BorrowedValue::Number(vol));
                    }
                    ScriptVideoCommand::SetMuted(muted) => {
                        self.set_video_property(id, PROP_VIDEO_MUTED, BorrowedValue::Bool(muted));
                    }
                    ScriptVideoCommand::SetLooping(enabled) => {
                        self.set_video_property(id, PROP_VIDEO_LOOP, BorrowedValue::Bool(enabled));
                    }
                    ScriptVideoCommand::SetLoopRange { start, end } => {
                        self.set_video_property(
                            id,
                            PROP_VIDEO_LOOP_START,
                            BorrowedValue::Number(start as f32),
                        );
                        self.set_video_property(
                            id,
                            PROP_VIDEO_LOOP_END,
                            BorrowedValue::Number(end as f32),
                        );
                    }
                }
            }
            let poster = self.video(id).and_then(|v| {
                if v.poster_asset_id != u32::MAX {
                    self.posters.get(&v.poster_asset_id).cloned()
                } else {
                    None
                }
            });
            if let Some(v) = self.video(id) {
                Self::sync_entry_to_bridge(v, &bridge, poster);
            }
        }
        flushed_any
    }

    #[inline]
    pub fn video(&self, id: VideoId) -> Option<&VideoEntry> {
        self.videos.get(id.as_usize()).filter(|v| v.alive)
    }

    #[inline]
    pub fn video_mut(&mut self, id: VideoId) -> Option<&mut VideoEntry> {
        self.videos.get_mut(id.as_usize()).filter(|v| v.alive)
    }

    pub fn active_videos(&self) -> impl Iterator<Item = (VideoId, &VideoEntry)> {
        self.videos
            .iter()
            .enumerate()
            .filter(|(_, v)| v.alive)
            .map(|(i, v)| (VideoId(i as u32), v))
    }

    pub fn set_solved_size(&mut self, id: VideoId, width: f32, height: f32) {
        if let Some(v) = self.video_mut(id) {
            v.solved_width = width;
            v.solved_height = height;
        }
    }

    /// Submit a newly decoded frame texture from the host decoder (`nux-video-host`).
    pub fn submit_decoded_frame(
        &mut self,
        id: VideoId,
        image: Rc<dyn RenderImage>,
        pts: f64,
        duration: Option<f64>,
    ) -> bool {
        let Some(v) = self.video_mut(id) else {
            return false;
        };
        v.frame_image = Some(image);
        v.frame_revision = v.frame_revision.wrapping_add(1);
        v.frame_pts = pts;
        if let Some(dur) = duration
            && dur.is_finite()
            && dur > 0.0
        {
            v.duration = dur;
        }
        if matches!(
            v.state,
            VideoPlaybackState::Opening
                | VideoPlaybackState::Seeking
                | VideoPlaybackState::Buffering
        ) {
            v.state = if v.paused || v.suspended {
                VideoPlaybackState::Ready
            } else {
                VideoPlaybackState::Playing
            };
        }
        if let Some(bridge) = v.script_bridge.clone() {
            Self::sync_entry_to_bridge(v, &bridge, None);
        }
        true
    }

    /// Drain queued host decoder actions for `id`.
    pub fn drain_decoder_actions(&mut self, id: VideoId) -> Vec<VideoDecoderAction> {
        let Some(v) = self.videos.get_mut(id.as_usize()) else {
            return Vec::new();
        };
        std::mem::take(&mut v.pending_actions)
    }

    pub fn set_video_property(
        &mut self,
        id: VideoId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let resolved_asset = match (property, value) {
            (PROP_IMAGE_ASSET_ID, BorrowedValue::Unsigned(aid)) => {
                Some((aid, None, self.assets.get(&aid).map(|a| a.duration)))
            }
            (PROP_IMAGE_ASSET_ID, BorrowedValue::Asset("") | BorrowedValue::Text("")) => {
                Some((u32::MAX, None, None))
            }
            (PROP_IMAGE_ASSET_ID, BorrowedValue::Asset(name) | BorrowedValue::Text(name)) => {
                let found = self
                    .asset_names
                    .get(name)
                    .and_then(|aid| self.assets.get(&aid).map(|a| (aid, Some(a.duration))))
                    .or_else(|| {
                        self.assets
                            .values()
                            .find(|a| a.source_key == name)
                            .map(|a| (a.asset_id, Some(a.duration)))
                    });
                match found {
                    Some((aid, dur)) => Some((aid, Some(name.to_owned()), dur)),
                    None => Some((u32::MAX, Some(name.to_owned()), None)),
                }
            }
            _ => None,
        };
        let resolved_poster = match (property, value) {
            (PROP_VIDEO_POSTER_ASSET_ID, BorrowedValue::Unsigned(pid)) => Some(pid),
            (PROP_VIDEO_POSTER_ASSET_ID, BorrowedValue::Asset("")) => Some(u32::MAX),
            (PROP_VIDEO_POSTER_ASSET_ID, BorrowedValue::Asset(name)) => {
                self.poster_names.get(name)
            }
            _ => None,
        };
        let Some(v) = self.video_mut(id) else {
            return false;
        };
        if let Some((aid, aname, asset_dur)) = resolved_asset {
            let changed = v.asset_id != aid || v.asset_name != aname;
            let had_source = v.asset_id != u32::MAX;
            v.asset_id = aid;
            v.asset_name = aname;
            if changed {
                if had_source {
                    v.position = 0.0;
                    v.ended = false;
                    v.frame_image = None;
                    v.frame_pts = 0.0;
                    v.playback_or_seek_started = false;
                    v.has_first_frame = false;
                    v.set_state(VideoPlaybackState::Opening);
                    v.seek_generation = v.seek_generation.saturating_add(1);
                    v.decoder_generation = v.decoder_generation.saturating_add(1);
                    v.source_generation = v.source_generation.saturating_add(1);
                }
                v.duration = asset_dur.filter(|d| *d > 0.0).unwrap_or(0.0);
                if v.duration > 0.0 {
                    v.push_media_event(
                        VIDEO_MEDIA_EVENT_DURATIONCHANGE,
                        EngineVideoMediaEvent::DurationChange(v.duration),
                    );
                }
                if !had_source && v.state != VideoPlaybackState::Opening && v.wants_play() {
                    v.pending_actions.push(VideoDecoderAction::Play);
                }
            } else if let Some(dur) = asset_dur
                && dur > 0.0
            {
                v.duration = dur;
            }
            return changed;
        }
        if let Some(pid) = resolved_poster {
            let c = v.poster_asset_id != pid;
            v.poster_asset_id = pid;
            return c;
        }
        match (property, value) {
            (PROP_IMAGE_ORIGIN_X, BorrowedValue::Number(n)) => {
                let c = v.origin_x.to_bits() != n.to_bits();
                v.origin_x = n;
                c
            }
            (PROP_IMAGE_ORIGIN_Y, BorrowedValue::Number(n)) => {
                let c = v.origin_y.to_bits() != n.to_bits();
                v.origin_y = n;
                c
            }
            (PROP_IMAGE_FIT, BorrowedValue::Unsigned(f)) => {
                let fit = ImageFit::from_u8(f as u8);
                let c = v.fit != fit;
                v.fit = fit;
                c
            }
            (PROP_VIDEO_AUTOPLAY, BorrowedValue::Unsigned(a)) => {
                let c = v.autoplay != a;
                v.autoplay = a;
                if a != 0 && v.paused {
                    v.paused = false;
                    v.playback_or_seek_started = true;
                    if v.state != VideoPlaybackState::Opening {
                        v.pending_actions.push(VideoDecoderAction::Play);
                    }
                }
                c
            }
            (PROP_VIDEO_LOOP, BorrowedValue::Bool(b)) => {
                let c = v.looping != b;
                v.looping = b;
                c
            }
            (PROP_VIDEO_MUTED, BorrowedValue::Bool(b)) => {
                let c = v.muted != b;
                v.muted = b;
                if c {
                    let eff = v.effective_volume();
                    v.pending_actions.push(VideoDecoderAction::Volume(eff));
                }
                c
            }
            (PROP_VIDEO_VOLUME, BorrowedValue::Number(vol)) => {
                if !vol.is_finite() {
                    return false;
                }
                let clamped = vol.clamp(0.0, 1.0);
                let c = v.volume.to_bits() != clamped.to_bits();
                v.volume = clamped;
                if c {
                    let eff = v.effective_volume();
                    v.pending_actions.push(VideoDecoderAction::Volume(eff));
                }
                c
            }
            (PROP_VIDEO_PLAYBACK_RATE, BorrowedValue::Number(rate)) => {
                if !rate.is_finite() {
                    return false;
                }
                let clamped = rate.clamp(0.25, 4.0);
                let c = v.playback_rate.to_bits() != clamped.to_bits();
                v.playback_rate = clamped;
                if c {
                    v.pending_actions.push(VideoDecoderAction::Rate(clamped));
                }
                c
            }
            (PROP_VIDEO_PRIORITY, BorrowedValue::Unsigned(p)) => {
                let c = v.priority != p;
                v.priority = p;
                c
            }
            (PROP_VIDEO_POSTER_ASSET_ID, BorrowedValue::Unsigned(pid)) => {
                let c = v.poster_asset_id != pid;
                v.poster_asset_id = pid;
                c
            }
            (PROP_VIDEO_AUDIO_POLICY, BorrowedValue::Unsigned(p)) => {
                let c = v.audio_policy != p;
                v.audio_policy = p;
                c
            }
            (PROP_VIDEO_READINESS, BorrowedValue::Unsigned(r)) => {
                let c = v.readiness != r;
                v.readiness = r;
                c
            }
            (PROP_VIDEO_REENTRY, BorrowedValue::Unsigned(r)) => {
                let c = v.reentry != r;
                v.reentry = r;
                c
            }
            (PROP_VIDEO_CAPTIONS, BorrowedValue::Text(s)) => {
                let c = v.captions != s;
                v.captions.clear();
                v.captions.push_str(s);
                c
            }
            (PROP_VIDEO_LOOP_START, BorrowedValue::Number(s)) => {
                let val = f64::from(s.max(0.0));
                let c = v.loop_start.to_bits() != val.to_bits();
                v.loop_start = val;
                c
            }
            (PROP_VIDEO_LOOP_END, BorrowedValue::Number(e)) => {
                let val = f64::from(e.max(0.0));
                let c = v.loop_end.to_bits() != val.to_bits();
                v.loop_end = val;
                c
            }
            (PROP_VIDEO_PAUSED, BorrowedValue::Bool(paused)) => {
                let c = v.paused != paused;
                v.paused = paused;
                if c {
                    if paused {
                        if v.state != VideoPlaybackState::Opening {
                            v.set_state(VideoPlaybackState::Paused);
                            v.pending_actions.push(VideoDecoderAction::Pause);
                            v.push_media_event(
                                VIDEO_MEDIA_EVENT_PAUSE,
                                EngineVideoMediaEvent::Pause,
                            );
                        }
                    } else {
                        v.playback_or_seek_started = true;
                        let was_ended = v.ended;
                        if was_ended {
                            v.ended = false;
                            v.position = v.loop_start;
                        }
                        if v.state != VideoPlaybackState::Opening {
                            if was_ended {
                                v.seek_generation = v.seek_generation.saturating_add(1);
                                v.set_state(VideoPlaybackState::Seeking);
                                v.pending_actions.push(VideoDecoderAction::Seek {
                                    seconds: v.position,
                                    generation: v.seek_generation,
                                });
                            } else {
                                v.set_state(VideoPlaybackState::Playing);
                            }
                            v.pending_actions.push(VideoDecoderAction::Play);
                            v.push_media_event(
                                VIDEO_MEDIA_EVENT_PLAYING,
                                EngineVideoMediaEvent::Playing,
                            );
                        }
                    }
                }
                c
            }
            (PROP_VIDEO_POSITION, BorrowedValue::Number(sec)) => {
                if !sec.is_finite() {
                    return false;
                }
                let target = f64::from(sec.max(0.0));
                let clamped = if v.duration > 0.0 {
                    target.min(v.duration)
                } else {
                    target
                };
                if v.position.to_bits() == clamped.to_bits() && v.playback_or_seek_started {
                    return false;
                }
                v.position = clamped;
                v.ended = false;
                v.playback_or_seek_started = true;
                if v.state != VideoPlaybackState::Opening {
                    v.seek_generation = v.seek_generation.saturating_add(1);
                    v.set_state(VideoPlaybackState::Seeking);
                    v.pending_actions.push(VideoDecoderAction::Seek {
                        seconds: clamped,
                        generation: v.seek_generation,
                    });
                }
                true
            }
            (PROP_VIDEO_DRAWN_BY_SCRIPT, BorrowedValue::Bool(b)) => {
                let c = v.drawn_by_script != b;
                v.drawn_by_script = b;
                c
            }
            _ => false,
        }
    }

    /// Advance all live video playback clocks by `dt` seconds. Zero cost when empty.
    pub fn advance(&mut self, dt: f32, tree: &TreeTable) -> VideoAdvanceStats {
        if self.videos.is_empty() {
            return VideoAdvanceStats::default();
        }
        let mut stats = VideoAdvanceStats::default();
        let step = f64::from(dt.max(0.0));
        for v in &mut self.videos {
            if !v.alive || !tree.is_idx_alive(v.node) {
                continue;
            }
            let hidden = tree.any_in_ancestry_has_flag(
                v.node,
                NodeFlags(
                    NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::HIDDEN_IN_PLACE.0,
                ),
            );
            if hidden && !v.suspended {
                v.suspended = true;
                if !v.paused && v.asset_id != u32::MAX {
                    v.pending_actions.push(VideoDecoderAction::Pause);
                }
            } else if !hidden && v.suspended {
                v.suspended = false;
                if !v.paused && !v.ended && v.asset_id != u32::MAX {
                    v.pending_actions.push(VideoDecoderAction::Play);
                }
            }
            if v.asset_id == u32::MAX
                || v.paused
                || v.suspended
                || v.suspension_mask != 0
                || v.ended
                || matches!(
                    v.state,
                    VideoPlaybackState::Opening
                        | VideoPlaybackState::Seeking
                        | VideoPlaybackState::Buffering
                        | VideoPlaybackState::Failed
                        | VideoPlaybackState::Disposed
                )
            {
                continue;
            }
            v.set_state(VideoPlaybackState::Playing);
            stats.playing_videos = stats.playing_videos.saturating_add(1);
            stats.owes_time = true;

            let advance_sec = step * f64::from(v.playback_rate.max(0.0));
            if advance_sec <= 0.0 {
                continue;
            }
            let end_bound = if v.loop_end > v.loop_start {
                if v.duration > 0.0 {
                    v.loop_end.min(v.duration)
                } else {
                    v.loop_end
                }
            } else {
                v.duration
            };
            v.position += advance_sec;
            if end_bound > 0.0 && v.position >= end_bound {
                if v.looping {
                    let span = (end_bound - v.loop_start).max(1e-6);
                    v.position = v.loop_start + ((v.position - v.loop_start) % span);
                    v.push_event(EngineVideoEvent::Looped);
                } else {
                    v.position = end_bound;
                    v.ended = true;
                    v.paused = true;
                    v.set_state(VideoPlaybackState::Ended);
                    v.push_media_event(VIDEO_MEDIA_EVENT_ENDED, EngineVideoMediaEvent::Ended);
                }
            }
            if (v.media_event_mask & VIDEO_MEDIA_EVENT_TIMEUPDATE) != 0
                && (v.position - v.last_timeupdate_sec).abs() >= 0.25
            {
                v.last_timeupdate_sec = v.position;
                let pos = v.position;
                v.push_media_event(
                    VIDEO_MEDIA_EVENT_TIMEUPDATE,
                    EngineVideoMediaEvent::TimeUpdate(pos),
                );
            }
        }
        stats
    }

    /// Whether `id` currently has a decoded poster image available to draw.
    pub fn has_poster_image(&self, id: VideoId) -> bool {
        self.video(id).is_some_and(|v| {
            v.poster_asset_id != u32::MAX && self.posters.contains_key(&v.poster_asset_id)
        })
    }

    /// Resolve the active texture (`frame_image` or poster fallback) for drawing or measurement.
    pub fn active_texture(&self, id: VideoId) -> Option<&dyn RenderImage> {
        let v = self.video(id)?;
        if v.holds_explicit_poster()
            && let Some(poster) = self.posters.get(&v.poster_asset_id)
        {
            return Some(poster.as_ref());
        }
        if let Some(frame) = v.frame_image.as_deref() {
            return Some(frame);
        }
        if v.poster_asset_id != u32::MAX {
            return self.posters.get(&v.poster_asset_id).map(Rc::as_ref);
        }
        None
    }

    /// Queue a host decision (`1=pause`, `6=suspend-reason`, `7=reenter`, `8=dispose`).
    /// Returns `Ok(changed)` or `Err(())` for invalid arguments/state.
    pub fn enqueue_host_command(
        &mut self,
        id: VideoId,
        kind: u32,
        value: f64,
        reason: u32,
    ) -> Result<Option<bool>, ()> {
        match kind {
            1 | 7 | 8 => {}
            6 if (value == 0.0 || value == 1.0) && matches!(reason, 1 | 2 | 4 | 8) => {}
            _ => return Err(()),
        }
        let Some(v) = self.video_mut(id) else {
            return Ok(None);
        };
        if matches!(
            v.state,
            VideoPlaybackState::Failed | VideoPlaybackState::Disposed
        ) && kind != 8
        {
            return Err(());
        }
        match kind {
            1 => {
                if !v.paused {
                    v.paused = true;
                    if v.state != VideoPlaybackState::Opening {
                        v.set_state(VideoPlaybackState::Paused);
                        v.pending_actions.push(VideoDecoderAction::Pause);
                        v.push_media_event(VIDEO_MEDIA_EVENT_PAUSE, EngineVideoMediaEvent::Pause);
                    }
                }
            }
            6 => {
                let was_suspended = v.suspension_mask != 0;
                let was_limited = (v.suspension_mask & 8) != 0;
                if value == 1.0 {
                    v.suspension_mask |= reason;
                } else {
                    v.suspension_mask &= !reason;
                }
                let is_suspended = v.suspension_mask != 0;
                let is_limited = (v.suspension_mask & 8) != 0;
                if was_limited != is_limited {
                    v.push_event(EngineVideoEvent::ResourceLimited(is_limited));
                }
                if !was_suspended && is_suspended {
                    v.pending_actions.push(VideoDecoderAction::Pause);
                } else if was_suspended && !is_suspended && v.wants_play() {
                    v.pending_actions.push(VideoDecoderAction::Play);
                }
            }
            7 => {
                let was_playing = v.wants_play();
                let is_opening = v.state == VideoPlaybackState::Opening;
                // Per defs/nuxie/video.json and video/properties.rs: reentry == 0 is Restart.
                if v.reentry == 0 {
                    v.position = if v.looping { v.loop_start } else { 0.0 };
                    v.ended = false;
                    v.paused = v.autoplay == 0;
                    v.playback_or_seek_started = true;
                    if !is_opening {
                        v.seek_generation = v.seek_generation.saturating_add(1);
                        v.set_state(VideoPlaybackState::Seeking);
                        v.pending_actions.push(VideoDecoderAction::Seek {
                            seconds: v.position,
                            generation: v.seek_generation,
                        });
                    }
                }
                if !is_opening {
                    if v.wants_play() {
                        if v.reentry == 0 || v.state != VideoPlaybackState::Playing {
                            v.pending_actions.push(VideoDecoderAction::Play);
                        }
                    } else if was_playing {
                        v.pending_actions.push(VideoDecoderAction::Pause);
                    }
                }
            }
            8 => {
                v.paused = true;
                v.frame_image = None;
                v.set_state(VideoPlaybackState::Disposed);
                v.pending_actions.push(VideoDecoderAction::Dispose);
            }
            _ => return Err(()),
        }
        Ok(Some(true))
    }

    /// Drain pending decoder actions and apply one decoder observation (`0..=6`).
    /// Returns `Ok(Some((actions, current_generation, changed)))` or `Ok(None)` if not found.
    pub fn step_host_observation(
        &mut self,
        id: VideoId,
        observation: u32,
        generation: u64,
        value: f64,
    ) -> Result<Option<(Vec<VideoDecoderAction>, u64, bool)>, ()> {
        if observation > 6 || (observation == 1 && (!value.is_finite() || value < 0.0)) {
            return Err(());
        }
        self.flush_script_video_commands();
        let Some(v) = self.video_mut(id) else {
            return Ok(None);
        };
        let before = (
            v.state,
            v.seek_generation,
            v.position.to_bits(),
            v.duration.to_bits(),
        );
        if observation == 6 && generation == v.seek_generation {
            if matches!(
                v.state,
                VideoPlaybackState::Failed | VideoPlaybackState::Disposed
            ) {
                return Ok(Some((Vec::new(), v.seek_generation, false)));
            }
            v.paused = true;
            v.set_state(VideoPlaybackState::Failed);
            v.push_event(EngineVideoEvent::Error);
            return Ok(Some((
                vec![VideoDecoderAction::Dispose],
                v.seek_generation,
                true,
            )));
        }
        let mut actions = std::mem::take(&mut v.pending_actions);
        if generation == v.seek_generation {
            match observation {
                1 => {
                    let was_opening = v.state == VideoPlaybackState::Opening;
                    if value > 0.0 && v.duration.to_bits() != value.to_bits() {
                        v.duration = value;
                        v.push_media_event(
                            VIDEO_MEDIA_EVENT_DURATIONCHANGE,
                            EngineVideoMediaEvent::DurationChange(value),
                        );
                    }
                    if was_opening {
                        v.set_state(VideoPlaybackState::Ready);
                        if v.position > 0.0 {
                            if v.duration > 0.0 {
                                v.position = v.position.min(v.duration);
                            }
                            v.playback_or_seek_started = true;
                            actions.push(VideoDecoderAction::Seek {
                                seconds: v.position,
                                generation: v.seek_generation,
                            });
                        }
                        if v.wants_play() {
                            v.playback_or_seek_started = true;
                            actions.push(VideoDecoderAction::Play);
                        }
                    }
                }
                2 => {
                    v.playback_or_seek_started = true;
                    v.set_state(VideoPlaybackState::Playing);
                    v.push_media_event(VIDEO_MEDIA_EVENT_PLAYING, EngineVideoMediaEvent::Playing);
                }
                3 => {
                    if v.looping {
                        v.position = v.loop_start;
                        v.ended = false;
                        v.seek_generation = v.seek_generation.saturating_add(1);
                        v.push_event(EngineVideoEvent::Looped);
                        actions.push(VideoDecoderAction::Seek {
                            seconds: v.loop_start,
                            generation: v.seek_generation,
                        });
                        if v.wants_play() {
                            actions.push(VideoDecoderAction::Play);
                        }
                    } else {
                        v.ended = true;
                        v.paused = true;
                        v.set_state(VideoPlaybackState::Ended);
                        v.push_media_event(VIDEO_MEDIA_EVENT_ENDED, EngineVideoMediaEvent::Ended);
                    }
                }
                4 => {
                    v.set_state(VideoPlaybackState::Buffering);
                }
                5 => {
                    v.paused = true;
                    v.set_state(VideoPlaybackState::Paused);
                    v.push_event(EngineVideoEvent::PlayBlocked);
                }
                _ => {}
            }
        }
        if v.state == VideoPlaybackState::Disposed {
            v.frame_image = None;
        }
        let after = (
            v.state,
            v.seek_generation,
            v.position.to_bits(),
            v.duration.to_bits(),
        );
        Ok(Some((actions, v.seek_generation, before != after)))
    }

    /// Present a decoded host frame image if `generation` matches the current seek generation.
    /// Returns `Ok(Some(changed))` or `Ok(None)` if not found.
    pub fn present_host_frame(
        &mut self,
        id: VideoId,
        generation: u64,
        pts: f64,
        make_image: impl FnOnce() -> Result<Rc<dyn RenderImage>, ()>,
    ) -> Result<Option<bool>, ()> {
        if !pts.is_finite() || pts < 0.0 {
            return Err(());
        }
        let Some(v) = self.video_mut(id) else {
            return Ok(None);
        };
        if generation != v.seek_generation
            || matches!(
                v.state,
                VideoPlaybackState::Failed | VideoPlaybackState::Disposed
            )
        {
            return Ok(Some(false));
        }
        let image = make_image()?;
        let was_first = !v.has_first_frame;
        let was_seeking = v.state == VideoPlaybackState::Seeking;
        v.frame_image = Some(image);
        v.frame_revision = v.frame_revision.wrapping_add(1);
        v.frame_pts = pts;
        v.has_first_frame = true;
        if v.wants_play() || was_seeking {
            v.playback_or_seek_started = true;
        }
        if was_first {
            v.push_event(EngineVideoEvent::FirstFrame);
        }
        if matches!(
            v.state,
            VideoPlaybackState::Opening
                | VideoPlaybackState::Seeking
                | VideoPlaybackState::Buffering
        ) {
            let next = if v.wants_play() {
                VideoPlaybackState::Playing
            } else if was_seeking {
                VideoPlaybackState::Paused
            } else {
                VideoPlaybackState::Ready
            };
            v.set_state(next);
        }
        Ok(Some(true))
    }

    pub fn pop_event(&mut self, id: VideoId) -> Option<EngineVideoEvent> {
        self.video_mut(id)?.events.pop_front()
    }

    pub fn set_media_event_mask(&mut self, id: VideoId, mask: u32) -> Result<Option<()>, ()> {
        if (mask & !VIDEO_MEDIA_EVENT_ALL) != 0 {
            return Err(());
        }
        let Some(v) = self.video_mut(id) else {
            return Ok(None);
        };
        v.media_event_mask = mask;
        Ok(Some(()))
    }

    pub fn pop_media_event(&mut self, id: VideoId) -> Option<EngineVideoMediaEvent> {
        self.video_mut(id)?.media_events.pop_front()
    }

    pub fn set_caption_track(
        &mut self,
        id: VideoId,
        language: String,
        cues: Vec<EngineCaptionCue>,
    ) -> Option<()> {
        let v = self.video_mut(id)?;
        v.caption_language = language;
        v.caption_cues = cues;
        Some(())
    }

    pub fn active_caption(&self, id: VideoId) -> Option<(&str, String)> {
        let v = self.video(id)?;
        let pos = v.position;
        let mut active = Vec::new();
        for cue in &v.caption_cues {
            if pos >= cue.start && pos < cue.end {
                active.push(cue.text.as_str());
            }
        }
        Some((v.caption_language.as_str(), active.join("\n")))
    }

    pub fn set_loop_range(&mut self, id: VideoId, start: f64, end: f64) -> Result<Option<()>, ()> {
        if !start.is_finite()
            || !end.is_finite()
            || start < 0.0
            || end < 0.0
            || (end > 0.0 && end <= start)
        {
            return Err(());
        }
        let Some(v) = self.video_mut(id) else {
            return Ok(None);
        };
        v.loop_start = start;
        v.loop_end = end;
        Ok(Some(()))
    }

    /// Measure a `Video` leaf node for Taffy using CSS replaced-element aspect-ratio sizing.
    pub fn measure_for_taffy(&self, id: VideoId, style: &Style, inputs: LayoutInput) -> Size<f32> {
        let natural = self
            .active_texture(id)
            .map(|img| Size {
                width: img.width() as f32,
                height: img.height() as f32,
            })
            .or_else(|| {
                let v = self.video(id)?;
                let asset = self.assets.get(&v.asset_id)?;
                (asset.width.is_finite()
                    && asset.height.is_finite()
                    && asset.width > 0.0
                    && asset.height > 0.0)
                    .then_some(Size {
                        width: asset.width,
                        height: asset.height,
                    })
            })
            .unwrap_or(Size {
                width: 0.0,
                height: 0.0,
            });
        resolve_replaced_size(style, inputs, natural)
    }

    /// Compute the image-space draw transform for `Video` fitting into its solved box.
    pub fn draw_transform(&self, id: VideoId, world: Mat2D) -> Option<(&dyn RenderImage, Mat2D)> {
        let v = self.video(id)?;
        if v.drawn_by_script {
            return None;
        }
        let img = self.active_texture(id)?;
        let iw = img.width() as f32;
        let ih = img.height() as f32;
        if iw <= 0.0 || ih <= 0.0 {
            return None;
        }
        let bw = if v.solved_width > 0.0 {
            v.solved_width
        } else {
            iw
        };
        let bh = if v.solved_height > 0.0 {
            v.solved_height
        } else {
            ih
        };
        let (sx, sy) = match v.fit {
            ImageFit::Fill => (bw / iw, bh / ih),
            ImageFit::Contain => {
                let s = (bw / iw).min(bh / ih);
                (s, s)
            }
            ImageFit::Cover => {
                let s = (bw / iw).max(bh / ih);
                (s, s)
            }
            ImageFit::FitWidth => {
                let s = bw / iw;
                (s, s)
            }
            ImageFit::FitHeight => {
                let s = bh / ih;
                (s, s)
            }
            ImageFit::None => (1.0, 1.0),
            ImageFit::ScaleDown => {
                let s = (bw / iw).min(bh / ih).min(1.0);
                (s, s)
            }
        };
        let dw = iw * sx;
        let dh = ih * sy;
        let ox = (bw - dw) * v.origin_x;
        let oy = (bh - dh) * v.origin_y;
        let local_fit = Mat2D::new(sx, 0.0, 0.0, sy, ox, oy);
        Some((img, world * local_fit))
    }
}

impl Default for VideoTable {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_table_clamps_volume_and_rate_rewinds_ended_and_rebinds_source() {
        let mut table = VideoTable::new();
        table.register_named_asset(
            "clip_a",
            VideoAssetEntry {
                asset_id: 1,
                source_key: "a.mp4".into(),
                content_type: "video/mp4".into(),
                duration: 4.0,
                width: 0.0,
                height: 0.0,
                encoded_bytes: None,
            },
        );
        table.register_named_asset(
            "clip_b",
            VideoAssetEntry {
                asset_id: 2,
                source_key: "b.mp4".into(),
                content_type: "video/mp4".into(),
                duration: 8.0,
                width: 0.0,
                height: 0.0,
                encoded_bytes: None,
            },
        );
        let id = table.alloc_video(NodeIdx(0));
        assert!(table.set_video_property(id, PROP_IMAGE_ASSET_ID, BorrowedValue::Asset("clip_a")));
        assert!(table.set_video_property(id, PROP_VIDEO_AUDIO_POLICY, BorrowedValue::Unsigned(3)));
        assert_eq!(table.video(id).unwrap().effective_audio_policy(), 3);

        // Volume clamps [0, 1] and rate clamps [0.25, 4.0]; non-finite is ignored.
        assert!(table.set_video_property(id, PROP_VIDEO_VOLUME, BorrowedValue::Number(0.5)));
        assert!(table.set_video_property(id, PROP_VIDEO_VOLUME, BorrowedValue::Number(2.0)));
        assert_eq!(table.video(id).unwrap().volume, 1.0);
        assert!(table.set_video_property(id, PROP_VIDEO_VOLUME, BorrowedValue::Number(-0.5)));
        assert_eq!(table.video(id).unwrap().volume, 0.0);
        assert_eq!(table.video(id).unwrap().effective_audio_policy(), 0);
        assert!(table.set_video_property(id, PROP_VIDEO_VOLUME, BorrowedValue::Number(0.5)));
        assert!(!table.set_video_property(id, PROP_VIDEO_VOLUME, BorrowedValue::Number(f32::NAN)));
        assert_eq!(table.video(id).unwrap().volume, 0.5);

        assert!(table.set_video_property(id, PROP_VIDEO_PLAYBACK_RATE, BorrowedValue::Number(0.1)));
        assert_eq!(table.video(id).unwrap().playback_rate, 0.25);
        assert!(table.set_video_property(id, PROP_VIDEO_PLAYBACK_RATE, BorrowedValue::Number(8.0)));
        assert_eq!(table.video(id).unwrap().playback_rate, 4.0);
        assert!(!table.set_video_property(
            id,
            PROP_VIDEO_PLAYBACK_RATE,
            BorrowedValue::Number(f32::INFINITY)
        ));
        assert_eq!(table.video(id).unwrap().playback_rate, 4.0);

        // Muted reports ambient (0) effective audio policy while retaining volume.
        assert!(table.set_video_property(id, PROP_VIDEO_MUTED, BorrowedValue::Bool(true)));
        assert_eq!(table.video(id).unwrap().effective_audio_policy(), 0);
        assert_eq!(table.video(id).unwrap().volume, 0.5);

        // Unchanged position does not re-seek (after decoder is Ready).
        let _ = table.step_host_observation(id, 1, 0, 4.0).unwrap();
        let _ = table.drain_decoder_actions(id);
        assert!(table.set_video_property(id, PROP_VIDEO_POSITION, BorrowedValue::Number(1.5)));
        assert!(!table.set_video_property(id, PROP_VIDEO_POSITION, BorrowedValue::Number(1.5)));
        assert_eq!(table.drain_decoder_actions(id).len(), 1);

        // Unpausing an ended video emits Seek(0) followed by Play.
        let v = table.video_mut(id).unwrap();
        v.ended = true;
        v.paused = true;
        v.position = 4.0;
        v.state = VideoPlaybackState::Ended;
        assert!(table.set_video_property(id, PROP_VIDEO_PAUSED, BorrowedValue::Bool(false)));
        let actions = table.drain_decoder_actions(id);
        assert!(matches!(
            actions.as_slice(),
            [
                VideoDecoderAction::Seek { seconds, .. },
                VideoDecoderAction::Play
            ] if *seconds == 0.0
        ));

        // Dynamic source swap resets position to 0 and preserves active reactive props.
        table.video_mut(id).unwrap().position = 2.0;
        assert!(table.set_video_property(id, PROP_IMAGE_ASSET_ID, BorrowedValue::Asset("clip_b")));
        let v = table.video(id).unwrap();
        assert_eq!(v.asset_id, 2);
        assert_eq!(v.position, 0.0);
        assert_eq!(v.duration, 8.0);
        assert!(!v.paused);
        assert!(v.muted);
        assert_eq!(v.volume, 0.5);
        assert_eq!(v.playback_rate, 4.0);
        assert_eq!(v.audio_policy, 3);

        // Empty "" clears source & poster without faulting.
        assert!(table.set_video_property(id, PROP_IMAGE_ASSET_ID, BorrowedValue::Asset("")));
        assert_eq!(table.video(id).unwrap().asset_id, u32::MAX);
        assert!(table.set_video_property(
            id,
            PROP_VIDEO_POSTER_ASSET_ID,
            BorrowedValue::Unsigned(7)
        ));
        assert!(table.set_video_property(id, PROP_VIDEO_POSTER_ASSET_ID, BorrowedValue::Asset("")));
        assert_eq!(table.video(id).unwrap().poster_asset_id, u32::MAX);

        // UNIV-8366 P2: VideoTable::advance must remain idle when assetId == u32::MAX
        // even when paused == false, and resume once a real source is bound.
        let tree = TreeTable::new(0);
        let vid = table.alloc_video(NodeIdx::ROOT);
        assert!(table.set_video_property(vid, PROP_IMAGE_ASSET_ID, BorrowedValue::Asset("clip_a")));
        assert!(table.set_video_property(vid, PROP_VIDEO_PAUSED, BorrowedValue::Bool(false)));
        let _ = table.step_host_observation(vid, 1, 0, 4.0).unwrap();
        let playing_stats = table.advance(0.5, &tree);
        assert_eq!(playing_stats.playing_videos, 1);
        assert!(playing_stats.owes_time);
        assert!(table.video(vid).unwrap().position > 0.0);

        assert!(table.set_video_property(vid, PROP_IMAGE_ASSET_ID, BorrowedValue::Asset("")));
        let cleared_stats = table.advance(0.5, &tree);
        assert_eq!(cleared_stats.playing_videos, 0);
        assert!(!cleared_stats.owes_time);
        let cleared = table.video(vid).unwrap();
        assert_eq!(cleared.position, 0.0);
        assert_eq!(cleared.state, VideoPlaybackState::Opening);

        assert!(table.set_video_property(vid, PROP_IMAGE_ASSET_ID, BorrowedValue::Asset("clip_b")));
        let opening_stats = table.advance(0.5, &tree);
        assert_eq!(opening_stats.playing_videos, 0);
        assert!(!opening_stats.owes_time);
        assert_eq!(table.video(vid).unwrap().state, VideoPlaybackState::Opening);

        let cur_gen = table.video(vid).unwrap().seek_generation;
        let _ = table
            .step_host_observation(vid, 1, cur_gen, 8.0)
            .expect("ready observation");
        let rebound_stats = table.advance(0.5, &tree);
        assert_eq!(rebound_stats.playing_videos, 1);
        assert!(rebound_stats.owes_time);
        assert_eq!(table.video(vid).unwrap().state, VideoPlaybackState::Playing);
        assert!((table.video(vid).unwrap().position - 0.5).abs() < 1e-6);
    }

    #[test]
    fn paused_video_with_explicit_poster_holds_poster_until_play_or_seek_frame() {
        use nux_render_api::RenderImageSizeState;
        use std::any::Any;

        struct StubFrame {
            size: RenderImageSizeState,
            w: u32,
            h: u32,
        }
        impl StubFrame {
            fn new(w: u32, h: u32) -> Rc<dyn RenderImage> {
                Rc::new(Self {
                    size: RenderImageSizeState::default(),
                    w,
                    h,
                })
            }
        }
        impl RenderImage for StubFrame {
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.size
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Self::new(self.w, self.h)
            }
            fn image_identity(&self) -> usize {
                (self.w as usize) << 16 | (self.h as usize)
            }
            fn width(&self) -> u32 {
                self.w
            }
            fn height(&self) -> u32 {
                self.h
            }
        }

        let poster_img = StubFrame::new(16, 16);
        let frame0_img = StubFrame::new(32, 32);
        let seek_img = StubFrame::new(48, 48);

        let mut table = VideoTable::new();
        table.register_named_asset(
            "clip.mp4",
            VideoAssetEntry {
                asset_id: 1,
                source_key: "clip.mp4".into(),
                content_type: "video/mp4".into(),
                duration: 5.0,
                width: 64.0,
                height: 32.0,
                encoded_bytes: None,
            },
        );
        table.register_poster(9, Rc::clone(&poster_img));

        let vid = table.alloc_video(NodeIdx::ROOT);
        assert!(table.set_video_property(
            vid,
            PROP_IMAGE_ASSET_ID,
            BorrowedValue::Asset("clip.mp4")
        ));
        assert!(table.set_video_property(
            vid,
            PROP_VIDEO_POSTER_ASSET_ID,
            BorrowedValue::Unsigned(9),
        ));
        assert!(table.video(vid).unwrap().paused);
        assert!(table.video(vid).unwrap().holds_explicit_poster());
        assert_eq!(table.active_texture(vid).unwrap().width(), 16);

        // Decoder ready + initial paused frame (including non-zero B-frame composition PTS 0.033)
        // must keep the explicit poster held until play or an explicit seek starts.
        let gen0 = table.video(vid).unwrap().seek_generation;
        table.step_host_observation(vid, 1, gen0, 5.0).unwrap();
        assert!(
            table
                .present_host_frame(vid, gen0, 0.033, || Ok(Rc::clone(&frame0_img)))
                .unwrap()
                .unwrap()
        );
        assert!(table.video(vid).unwrap().holds_explicit_poster());
        assert_eq!(table.active_texture(vid).unwrap().width(), 16);

        // An explicit seek to 0.0 clears holds_explicit_poster and switches to the decoded seek frame.
        assert!(table.set_video_property(vid, PROP_VIDEO_POSITION, BorrowedValue::Number(0.0)));
        assert_eq!(table.video(vid).unwrap().state, VideoPlaybackState::Seeking);
        let gen1 = table.video(vid).unwrap().seek_generation;
        assert_eq!(gen1, gen0 + 1);
        assert!(
            table
                .present_host_frame(vid, gen1, 0.0, || Ok(Rc::clone(&seek_img)))
                .unwrap()
                .unwrap()
        );
        assert!(table.video(vid).unwrap().playback_or_seek_started);
        assert!(!table.video(vid).unwrap().holds_explicit_poster());
        assert_eq!(table.video(vid).unwrap().state, VideoPlaybackState::Paused);
        assert_eq!(table.active_texture(vid).unwrap().width(), 48);

        // Suspended autoplay video (wants_play() == false) must not flip playback_or_seek_started
        // on an unsolicited initial frame.
        let vid_susp = table.alloc_video(NodeIdx::ROOT);
        table.set_video_property(
            vid_susp,
            PROP_IMAGE_ASSET_ID,
            BorrowedValue::Asset("clip.mp4"),
        );
        table.set_video_property(
            vid_susp,
            PROP_VIDEO_POSTER_ASSET_ID,
            BorrowedValue::Unsigned(9),
        );
        table.enqueue_host_command(vid_susp, 6, 1.0, 2).unwrap();
        table.step_host_observation(vid_susp, 1, 0, 5.0).unwrap();
        table
            .present_host_frame(vid_susp, 0, 0.033, || Ok(Rc::clone(&frame0_img)))
            .unwrap();
        assert!(!table.video(vid_susp).unwrap().playback_or_seek_started);
        assert!(table.video(vid_susp).unwrap().holds_explicit_poster());
        assert_eq!(table.active_texture(vid_susp).unwrap().width(), 16);
    }

    #[test]
    fn reentry_command_respects_zero_restart_polarity_and_autoplay_pause_state() {
        let mut table = VideoTable::new();
        table.register_named_asset(
            "clip.mp4",
            VideoAssetEntry {
                asset_id: 1,
                source_key: "clip.mp4".into(),
                content_type: "video/mp4".into(),
                duration: 5.0,
                width: 64.0,
                height: 32.0,
                encoded_bytes: None,
            },
        );
        let tree = TreeTable::new(0);
        // Default reentry == 0 (Restart), autoplay == 1.
        let vid = table.alloc_video(NodeIdx::ROOT);
        table.set_video_property(vid, PROP_IMAGE_ASSET_ID, BorrowedValue::Asset("clip.mp4"));
        table.set_video_property(vid, PROP_VIDEO_AUTOPLAY, BorrowedValue::Unsigned(1));
        table.step_host_observation(vid, 1, 0, 5.0).unwrap();
        table.video_mut(vid).unwrap().position = 2.5;
        let _ = table.drain_decoder_actions(vid);

        table.enqueue_host_command(vid, 7, 0.0, 0).unwrap();
        let v = table.video(vid).unwrap();
        assert_eq!(v.state, VideoPlaybackState::Seeking);
        assert_eq!(v.seek_generation, 1);
        assert_eq!(v.position, 0.0);
        assert!(!v.paused);
        let actions = table.drain_decoder_actions(vid);
        assert_eq!(
            actions,
            vec![
                VideoDecoderAction::Seek {
                    seconds: 0.0,
                    generation: 1
                },
                VideoDecoderAction::Play,
            ]
        );
        // advance() must preserve Seeking until a frame or Playing observation arrives.
        let seek_adv = table.advance(0.25, &tree);
        assert_eq!(seek_adv.playing_videos, 0);
        assert!(!seek_adv.owes_time);
        assert_eq!(table.video(vid).unwrap().state, VideoPlaybackState::Seeking);

        // Once Playing observation arrives, advance resumes normal playback.
        table.step_host_observation(vid, 2, 1, 0.0).unwrap();
        assert_eq!(table.video(vid).unwrap().state, VideoPlaybackState::Playing);
        let play_adv = table.advance(0.25, &tree);
        assert_eq!(play_adv.playing_videos, 1);
        assert!(play_adv.owes_time);

        // reentry == 0 with autoplay == 0 transitions to Seeking and sets paused = true.
        let vid_paused = table.alloc_video(NodeIdx::ROOT);
        table.set_video_property(
            vid_paused,
            PROP_IMAGE_ASSET_ID,
            BorrowedValue::Asset("clip.mp4"),
        );
        table.step_host_observation(vid_paused, 1, 0, 5.0).unwrap();
        table.set_video_property(vid_paused, PROP_VIDEO_PAUSED, BorrowedValue::Bool(false));
        table.video_mut(vid_paused).unwrap().position = 1.5;
        let _ = table.drain_decoder_actions(vid_paused);

        table.enqueue_host_command(vid_paused, 7, 0.0, 0).unwrap();
        let vp = table.video(vid_paused).unwrap();
        assert_eq!(vp.state, VideoPlaybackState::Seeking);
        assert!(vp.paused);
        assert_eq!(vp.seek_generation, 1);
        assert_eq!(vp.position, 0.0);
        let actions_p = table.drain_decoder_actions(vid_paused);
        assert_eq!(
            actions_p,
            vec![
                VideoDecoderAction::Seek {
                    seconds: 0.0,
                    generation: 1
                },
                VideoDecoderAction::Pause,
            ]
        );

        // reentry == 1 (Continue) does NOT seek or emit redundant Play when already Playing.
        let vid_cont = table.alloc_video(NodeIdx::ROOT);
        table.set_video_property(
            vid_cont,
            PROP_IMAGE_ASSET_ID,
            BorrowedValue::Asset("clip.mp4"),
        );
        table.set_video_property(vid_cont, PROP_VIDEO_REENTRY, BorrowedValue::Unsigned(1));
        table.set_video_property(vid_cont, PROP_VIDEO_AUTOPLAY, BorrowedValue::Unsigned(1));
        table.step_host_observation(vid_cont, 1, 0, 5.0).unwrap();
        table.step_host_observation(vid_cont, 2, 0, 0.0).unwrap();
        table.video_mut(vid_cont).unwrap().position = 2.0;
        let _ = table.drain_decoder_actions(vid_cont);

        table.enqueue_host_command(vid_cont, 7, 0.0, 0).unwrap();
        let vc = table.video(vid_cont).unwrap();
        assert_eq!(vc.seek_generation, 0);
        assert_eq!(vc.position, 2.0);
        assert_eq!(vc.state, VideoPlaybackState::Playing);
        assert!(table.drain_decoder_actions(vid_cont).is_empty());

        // Reenter while Opening stays Opening and defers Play until Ready arrives.
        let vid_open = table.alloc_video(NodeIdx::ROOT);
        table.set_video_property(
            vid_open,
            PROP_IMAGE_ASSET_ID,
            BorrowedValue::Asset("clip.mp4"),
        );
        table.set_video_property(vid_open, PROP_VIDEO_AUTOPLAY, BorrowedValue::Unsigned(1));
        table.enqueue_host_command(vid_open, 7, 0.0, 0).unwrap();
        assert_eq!(
            table.video(vid_open).unwrap().state,
            VideoPlaybackState::Opening
        );
        assert_eq!(table.video(vid_open).unwrap().seek_generation, 0);
        assert!(table.drain_decoder_actions(vid_open).is_empty());
        let (ready_actions, _, _) = table
            .step_host_observation(vid_open, 1, 0, 5.0)
            .unwrap()
            .unwrap();
        assert_eq!(ready_actions, vec![VideoDecoderAction::Play]);
        // Duplicate Ready must not re-emit spurious Play or Seek.
        let (dup_ready_actions, _, _) = table
            .step_host_observation(vid_open, 1, 0, 5.0)
            .unwrap()
            .unwrap();
        assert!(dup_ready_actions.is_empty());

        // Failed video rejects Reenter (only Dispose kind 8 is permitted).
        let vid_fail = table.alloc_video(NodeIdx::ROOT);
        table.set_video_property(
            vid_fail,
            PROP_IMAGE_ASSET_ID,
            BorrowedValue::Asset("clip.mp4"),
        );
        table.step_host_observation(vid_fail, 6, 0, 0.0).unwrap();
        assert_eq!(
            table.video(vid_fail).unwrap().state,
            VideoPlaybackState::Failed
        );
        assert!(table.enqueue_host_command(vid_fail, 7, 0.0, 0).is_err());
        assert_eq!(
            table.video(vid_fail).unwrap().state,
            VideoPlaybackState::Failed
        );
        assert!(table.enqueue_host_command(vid_fail, 8, 0.0, 0).is_ok());
        assert_eq!(
            table.video(vid_fail).unwrap().state,
            VideoPlaybackState::Disposed
        );
    }

    #[test]
    fn opening_video_does_not_promote_to_playing_or_spin_owes_time_before_ready() {
        let mut table = VideoTable::new();
        table.register_named_asset(
            "missing.mp4",
            VideoAssetEntry {
                asset_id: 1,
                source_key: "missing.mp4".into(),
                content_type: "video/mp4".into(),
                duration: 0.0,
                width: 64.0,
                height: 32.0,
                encoded_bytes: None,
            },
        );
        let tree = TreeTable::new(0);
        let vid = table.alloc_video(NodeIdx::ROOT);
        table.set_video_property(
            vid,
            PROP_IMAGE_ASSET_ID,
            BorrowedValue::Asset("missing.mp4"),
        );
        table.set_video_property(vid, PROP_VIDEO_AUTOPLAY, BorrowedValue::Unsigned(1));
        assert_eq!(table.video(vid).unwrap().state, VideoPlaybackState::Opening);

        // While Opening (e.g., byte fetch failed / pending), advance stays idle.
        let stats = table.advance(1.0 / 60.0, &tree);
        assert_eq!(stats.playing_videos, 0);
        assert!(!stats.owes_time);
        assert_eq!(table.video(vid).unwrap().state, VideoPlaybackState::Opening);
        assert_eq!(table.video(vid).unwrap().position, 0.0);

        // Once retried bytes succeed and Ready is observed, advance promotes and plays.
        let (actions, _, _) = table
            .step_host_observation(vid, 1, 0, 5.0)
            .unwrap()
            .unwrap();
        assert!(actions.contains(&VideoDecoderAction::Play));
        assert_eq!(table.video(vid).unwrap().state, VideoPlaybackState::Ready);
        let stats_ready = table.advance(0.25, &tree);
        assert_eq!(stats_ready.playing_videos, 1);
        assert!(stats_ready.owes_time);
        assert_eq!(table.video(vid).unwrap().state, VideoPlaybackState::Playing);
        assert!((table.video(vid).unwrap().position - 0.25).abs() < 1e-6);
    }

    #[test]
    fn reregistering_video_asset_resets_open_video_generation_frame_and_ready_state() {
        let mut table = VideoTable::new();
        table.register_named_asset(
            "hero.mp4",
            VideoAssetEntry {
                asset_id: 7,
                source_key: "v1".into(),
                content_type: "video/mp4".into(),
                duration: 4.0,
                width: 320.0,
                height: 180.0,
                encoded_bytes: Some(vec![1, 2, 3]),
            },
        );
        let tree = TreeTable::new(0);
        let vid = table.alloc_video(NodeIdx::ROOT);
        assert!(table.set_video_property(
            vid,
            PROP_IMAGE_ASSET_ID,
            BorrowedValue::Asset("hero.mp4")
        ));
        assert!(table.set_video_property(vid, PROP_VIDEO_PAUSED, BorrowedValue::Bool(false)));
        table.step_host_observation(vid, 1, 0, 4.0).unwrap();
        table.advance(0.5, &tree);
        let old_src_gen = table.video(vid).unwrap().source_generation;
        let old_dec_gen = table.video(vid).unwrap().decoder_generation;
        assert_eq!(table.video(vid).unwrap().state, VideoPlaybackState::Playing);
        assert!(table.video(vid).unwrap().position > 0.0);

        table.register_named_asset(
            "hero.mp4",
            VideoAssetEntry {
                asset_id: 7,
                source_key: "v2".into(),
                content_type: "video/mp4".into(),
                duration: 9.0,
                width: 640.0,
                height: 360.0,
                encoded_bytes: Some(vec![4, 5, 6]),
            },
        );
        let reset = table.video(vid).unwrap();
        assert_eq!(reset.state, VideoPlaybackState::Opening);
        assert!(!reset.has_first_frame);
        assert!(reset.frame_image.is_none());
        assert_eq!(reset.position, 0.0);
        assert!((reset.duration - 9.0).abs() < 1e-6);
        assert!(reset.source_generation > old_src_gen);
        assert!(reset.decoder_generation > old_dec_gen);
        assert!(reset.pending_actions.contains(&VideoDecoderAction::Dispose));
    }
}
