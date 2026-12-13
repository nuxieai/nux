//! Shared decoded frame and decoder trait types for platform media players.
use nuxie_runtime::video::playback::{DecoderAction, Playback};

pub struct Frame {
    pub generation: u64,
    pub pts: f64,
    pub width: u32,
    pub height: u32,
    pub pixels: FramePixels,
}

/// Where a decoded frame's pixels are.
pub enum FramePixels {
    /// `width * height * 4` sRGB bytes, top row first, copied to the CPU by a
    /// platform adapter.
    Rgba(Vec<u8>),
    /// A browser frame drawn into its player's GPU-backed canvas. Copy it on
    /// the GPU, or read it back with `CanvasFrame::read_rgba` where the
    /// renderer cannot. Valid until the player captures its next frame.
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    Canvas(crate::browser::CanvasFrame),
    /// An Apple frame in AVFoundation's IOSurface-backed pixel buffer, which
    /// the Metal renderer samples in place.
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "tvos",
        target_os = "visionos"
    ))]
    PixelBuffer(crate::apple::PixelBuffer),
    /// An Android frame in the decoder's hardware buffer, which the Vulkan
    /// renderer imports and converts on the GPU.
    #[cfg(target_os = "android")]
    HardwareBuffer(crate::android::HardwareBufferFrame),
}

impl Frame {
    /// The frame's bytes when the platform adapter copied them to the CPU.
    pub fn rgba(&self) -> Option<&[u8]> {
        match &self.pixels {
            FramePixels::Rgba(rgba) => Some(rgba),
            #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
            FramePixels::Canvas(_) => None,
            #[cfg(any(
                target_os = "macos",
                target_os = "ios",
                target_os = "tvos",
                target_os = "visionos"
            ))]
            FramePixels::PixelBuffer(_) => None,
            #[cfg(target_os = "android")]
            FramePixels::HardwareBuffer(_) => None,
        }
    }
}

pub use nuxie_runtime::video::sync::MediaClock;

/// Implementations release all decoder/audio resources when dropped.
pub trait Decoder {
    type Error;
    /// None means unavailable, including while a seek is pending.
    fn clock(&self) -> Option<MediaClock> {
        None
    }
    /// Return success only after native resources are released. Failed closes
    /// are retried while the owning scene retains its allocation.
    fn close(&mut self) -> Result<(), Self::Error> {
        self.apply(DecoderAction::Dispose)
    }
    fn apply(&mut self, action: DecoderAction) -> Result<(), Self::Error>;
    fn tick(&mut self, playback: &mut Playback) -> Result<Option<Frame>, Self::Error>;
}
