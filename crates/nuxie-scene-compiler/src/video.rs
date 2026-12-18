//! Authored settings and the video targets of native playback bindings.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::image_box::NormalizedImageCrop;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum VideoAssetSource {
    Uri(String),
    Asset(VideoAssetUri),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VideoAssetUri {
    pub uri: String,
}

impl VideoAssetSource {
    pub fn asset_id(&self) -> Result<&str, String> {
        let uri = match self {
            Self::Uri(uri) => uri,
            Self::Asset(asset) => &asset.uri,
        };
        let id = uri
            .strip_prefix("asset:")
            .ok_or("Video sources must reference a retained Nuxie asset")?;
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~'))
        {
            return Err("Video sources require one non-empty asset id segment".into());
        }
        Ok(id)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(u32)]
pub enum VideoAudioPolicy {
    #[default]
    Automatic = 0,
    Mix = 1,
    Duck = 2,
    Exclusive = 3,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(u32)]
pub enum VideoReadiness {
    #[default]
    Poster = 0,
    FirstFrame = 1,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(u32)]
pub enum VideoReentry {
    #[default]
    Restart = 0,
    Resume = 1,
    PreserveCompleted = 2,
}

/// Properties live on the existing View AST with systemId `Video`.
/// Unrelated style/layout props remain owned by ordinary scene lowering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AuthoredVideo {
    pub source: Option<VideoAssetSource>,
    pub poster: Option<VideoAssetSource>,
    pub autoplay: bool,
    #[serde(rename = "loop")]
    pub looping: bool,
    pub muted: bool,
    pub volume: f32,
    pub playback_rate: f32,
    pub loop_start: f64,
    pub loop_end: f64,
    pub priority: u32,
    pub audio_policy: VideoAudioPolicy,
    pub readiness: VideoReadiness,
    pub readiness_timeout: f64,
    pub reentry: VideoReentry,
    pub optional: bool,
    pub crop: Option<NormalizedImageCrop>,
    /// The name the drawing scripts that read it find it by, set only when
    /// they alone draw it.
    pub script_name: Option<String>,
}

impl Default for AuthoredVideo {
    fn default() -> Self {
        Self {
            source: None,
            poster: None,
            autoplay: false,
            looping: false,
            muted: false,
            volume: 1.0,
            playback_rate: 1.0,
            loop_start: 0.0,
            loop_end: 0.0,
            priority: 0,
            audio_policy: VideoAudioPolicy::Automatic,
            readiness: VideoReadiness::Poster,
            readiness_timeout: 5.0,
            reentry: VideoReentry::Restart,
            optional: false,
            crop: None,
            script_name: None,
        }
    }
}

impl AuthoredVideo {
    pub fn from_props(props: &Map<String, Value>) -> Result<Self, String> {
        if let Some(mode) = props.get("resizeMode") {
            if !matches!(mode.as_str(), Some("cover" | "contain")) {
                return Err("Video resizeMode must be cover or contain".into());
            }
        }
        let value: Self = serde_json::from_value(Value::Object(props.clone()))
            .map_err(|error| format!("Invalid video properties: {error}"))?;
        value.validate()?;
        Ok(value)
    }

    pub fn validate(&self) -> Result<(), String> {
        for source in [&self.source, &self.poster].into_iter().flatten() {
            source.asset_id()?;
        }
        if !self.volume.is_finite() || !(0.0..=1.0).contains(&self.volume) {
            return Err("Video volume must be between zero and one".into());
        }
        if !self.playback_rate.is_finite() || self.playback_rate <= 0.0 {
            return Err("Video playbackRate must be finite and positive".into());
        }
        if !self.loop_start.is_finite()
            || self.loop_start < 0.0
            || !self.loop_end.is_finite()
            || (self.loop_end != 0.0 && self.loop_end <= self.loop_start)
        {
            return Err("Video loopEnd must be zero or greater than loopStart".into());
        }
        if !self.readiness_timeout.is_finite() || !(0.0..=60.0).contains(&self.readiness_timeout) {
            return Err("Video readinessTimeout must be between zero and sixty seconds".into());
        }
        if let Some(crop) = self.crop {
            if ![crop.x, crop.y, crop.width, crop.height]
                .iter()
                .all(|n| n.is_finite())
                || crop.x < 0.0
                || crop.y < 0.0
                || crop.width <= 0.0
                || crop.height <= 0.0
                || crop.x + crop.width > 1.0
                || crop.y + crop.height > 1.0
            {
                return Err(
                    "Video crop must be a positive rectangle inside normalized source bounds"
                        .into(),
                );
            }
        }
        Ok(())
    }

    /// Drafts may contain placeholders; published required media may not.
    pub fn validate_for_publish(&self) -> Result<(), String> {
        self.validate()?;
        if self.source.is_none() && !self.optional {
            return Err("Video requires a resolved asset or an explicit optional fallback".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn draft_placeholder_requires_explicit_fallback_to_publish() {
        let mut video = AuthoredVideo::from_props(&Map::new()).unwrap();
        assert!(video.validate_for_publish().is_err());
        video.optional = true;
        assert!(video.validate_for_publish().is_ok());
    }

    #[test]
    fn settings_and_retained_sources_round_trip_without_preview_state() {
        let props = json!({"source": {"uri":"asset:greeting"},
            "poster":"asset:poster", "autoplay":true, "loop":true,
            "muted":true, "volume":0.25, "playbackRate":1.5,
            "loopStart":1, "loopEnd":3, "audioPolicy":"mix",
            "readiness":"firstFrame", "reentry":"resume",
            "crop":{"x":0.2,"y":0.0,"width":0.5,"height":1.0},
            "style":{"width":300}, "currentTime":2.0});
        let video = AuthoredVideo::from_props(props.as_object().unwrap()).unwrap();
        assert_eq!(
            video.source.as_ref().unwrap().asset_id().unwrap(),
            "greeting"
        );
        assert!(video.validate_for_publish().is_ok());
        let saved = serde_json::to_value(&video).unwrap();
        assert!(saved.get("currentTime").is_none());
        assert_eq!(
            serde_json::from_value::<AuthoredVideo>(saved).unwrap(),
            video
        );
    }

    #[test]
    fn invalid_sources_and_playback_ranges_are_rejected() {
        for props in [
            json!({"source":"asset:../escape"}),
            json!({"source":"https://provider/video"}),
            json!({"source":{"uri":"asset:clip", "extra":true}}),
            json!({"volume":2}),
            json!({"playbackRate":0}),
            json!({"loopStart":3,"loopEnd":2}),
            json!({"readinessTimeout":61}),
            json!({"audioPolicy":"unknown"}),
            json!({"crop":{"x":0.8,"y":0,"width":0.5,"height":1}}),
        ] {
            assert!(
                AuthoredVideo::from_props(props.as_object().unwrap()).is_err(),
                "{props}"
            );
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoBindingTarget {
    Paused,
    Muted,
    Volume,
    Loop,
    PlaybackRate,
    CurrentTime,
    Duration,
    Ended,
}

impl VideoBindingTarget {
    pub const fn is_boolean(self) -> bool {
        matches!(self, Self::Paused | Self::Muted | Self::Loop | Self::Ended)
    }
    pub const fn property_key(self) -> u16 {
        match self {
            Self::Paused => 60016,
            Self::Muted => 60005,
            Self::Volume => 60006,
            Self::Loop => 60004,
            Self::PlaybackRate => 60007,
            Self::CurrentTime => 60017,
            Self::Duration => 60018,
            Self::Ended => 60019,
        }
    }
    pub fn from_property_key(key: u16) -> Option<Self> {
        [
            Self::Paused,
            Self::Muted,
            Self::Volume,
            Self::Loop,
            Self::PlaybackRate,
            Self::CurrentTime,
        ]
        .into_iter()
        .find(|target| target.property_key() == key)
    }

    pub fn from_property(name: &str) -> Option<Self> {
        Some(match name {
            "paused" => Self::Paused,
            "muted" => Self::Muted,
            "volume" => Self::Volume,
            "loop" => Self::Loop,
            "playbackRate" => Self::PlaybackRate,
            "currentTime" => Self::CurrentTime,
            "duration" => Self::Duration,
            "ended" => Self::Ended,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoBinding {
    pub target: VideoBindingTarget,
    pub binding: crate::SceneViewNumberBinding,
}
