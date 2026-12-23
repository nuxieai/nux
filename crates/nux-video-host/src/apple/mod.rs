//! AVFoundation playback without a native view overlay. AVPlayer owns A/V
//! timing; each frame is handed over in AVFoundation's IOSurface-backed pixel
//! buffer, which the Metal renderer samples in place. This path does not claim
//! a known hardware decode path. All methods, including Drop, run on the main
//! thread.
use nux_kernels::video::playback::{
    AudioPolicy, Command, DecoderAction, Playback, SuspensionReason,
};
use std::{
    ffi::{CString, c_char, c_void},
    marker::PhantomData,
    ptr::NonNull,
    rc::Rc,
};

unsafe extern "C" {
    fn nux_video_apple_is_main_thread() -> bool;
    fn nux_video_apple_open(source: *const c_char, generation: u64) -> *mut c_void;
    fn nux_video_apple_close(handle: *mut c_void);
    fn nux_video_apple_clock(
        handle: *mut c_void,
        generation: *mut u64,
        seconds: *mut f64,
        rate: *mut f64,
        playing: *mut bool,
    ) -> bool;
    fn nux_video_apple_audio_policy(handle: *mut c_void, policy: u32, managed: bool);
    fn nux_video_apple_audio_status(handle: *mut c_void) -> u32;
    fn nux_video_apple_action(handle: *mut c_void, action: i32, value: f64, generation: u64);
    fn nux_video_apple_poll(
        handle: *mut c_void,
        generation: *mut u64,
        time: *mut f64,
        width: *mut u32,
        height: *mut u32,
    ) -> i32;
    fn nux_video_apple_take_pixel_buffer(handle: *mut c_void) -> *mut c_void;
    fn nux_video_apple_pixel_buffer_release(pixel_buffer: *mut c_void);
    fn nux_video_apple_pixel_buffer_read_rgba(
        pixel_buffer: *mut c_void,
        out: *mut u8,
        capacity: usize,
    ) -> bool;
    fn nux_video_apple_pixel_buffer_first_pixel(pixel_buffer: *mut c_void, out: *mut u8) -> bool;
    fn nux_video_apple_pump(seconds: f64);
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppleError {
    MainThreadRequired,
    InvalidSource,
    UnsupportedDecodeMode,
    OpenFailed,
    DecodeFailed,
    FrameTooLarge,
    SourceMaterializationFailed,
    Disposed,
}

pub use crate::scene::{Frame, FramePixels};

/// A decoded frame in AVFoundation's IOSurface-backed 32BGRA `CVPixelBuffer`.
/// Pass it to `NativeMetalFactory::import_pixel_buffer` or
/// `nux_player_video_present_metal_pixel_buffer`, which sample it in place and
/// hold their own reference; `read_rgba` copies it to the CPU for checks.
/// Dropping it releases this reference.
pub struct PixelBuffer {
    buffer: NonNull<c_void>,
    width: u32,
    height: u32,
}

impl PixelBuffer {
    /// The `CVPixelBufferRef`, valid while this value lives.
    pub fn as_ptr(&self) -> NonNull<c_void> {
        self.buffer
    }

    /// The top-left pixel as RGBA, a color oracle that copies four bytes.
    pub fn first_pixel(&self) -> Option<[u8; 4]> {
        let mut pixel = [0; 4];
        unsafe {
            nux_video_apple_pixel_buffer_first_pixel(self.buffer.as_ptr(), pixel.as_mut_ptr())
        }
        .then_some(pixel)
    }

    /// Top-row-first RGBA bytes, the frame's pixels as the byte path reads them.
    pub fn read_rgba(&self) -> Option<Vec<u8>> {
        let len = usize::try_from(self.width)
            .ok()?
            .checked_mul(usize::try_from(self.height).ok()?)?
            .checked_mul(4)?;
        let mut rgba = Vec::new();
        rgba.try_reserve_exact(len).ok()?;
        rgba.resize(len, 0);
        unsafe {
            nux_video_apple_pixel_buffer_read_rgba(
                self.buffer.as_ptr(),
                rgba.as_mut_ptr(),
                rgba.len(),
            )
        }
        .then_some(rgba)
    }
}

impl Drop for PixelBuffer {
    fn drop(&mut self) {
        unsafe { nux_video_apple_pixel_buffer_release(self.buffer.as_ptr()) }
    }
}
pub enum Observation {
    Ready {
        generation: u64,
        duration: f64,
    },
    Playing(u64),
    Ended(u64),
    Frame(Frame),
    /// Actual decoded image selected by a successful seek in this generation.
    SelectedSeekFrame(Frame),
}
/// Session ownership is explicit because AVAudioSession is process-wide.
/// Apps with an existing audio engine keep ownership and implement authored
/// mix/duck/exclusive policy themselves. RuntimeManaged delegates ownership
/// while any audible video is playing; muted videos never activate a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioSessionOwnership {
    HostManaged,
    RuntimeManaged,
}
pub struct ApplePlayer {
    handle: Option<NonNull<c_void>>,
    max_frame_bytes: usize,
    _main_thread: PhantomData<Rc<()>>,
}
impl ApplePlayer {
    /// `source` is a retained local filename or host-resolved URL. Embedded
    /// content is materialized by the caller's cache, not per decoded frame.
    pub fn open(source: &str, generation: u64, max_frame_bytes: usize) -> Result<Self, AppleError> {
        Self::open_with_audio(
            source,
            generation,
            max_frame_bytes,
            AudioPolicy::Ambient,
            AudioSessionOwnership::HostManaged,
        )
    }
    pub fn open_with_audio(
        source: &str,
        generation: u64,
        max_frame_bytes: usize,
        policy: AudioPolicy,
        ownership: AudioSessionOwnership,
    ) -> Result<Self, AppleError> {
        if !unsafe { nux_video_apple_is_main_thread() } {
            return Err(AppleError::MainThreadRequired);
        }
        let source = CString::new(source).map_err(|_| AppleError::InvalidSource)?;
        let handle = NonNull::new(unsafe { nux_video_apple_open(source.as_ptr(), generation) })
            .ok_or(AppleError::OpenFailed)?;
        unsafe {
            nux_video_apple_audio_policy(
                handle.as_ptr(),
                policy as u32,
                ownership == AudioSessionOwnership::RuntimeManaged,
            );
        }
        Ok(Self {
            handle: Some(handle),
            max_frame_bytes,
            _main_thread: PhantomData,
        })
    }
    pub fn apply(&mut self, action: DecoderAction) -> Result<(), AppleError> {
        let handle = self.handle.ok_or(AppleError::Disposed)?;
        let (code, value, generation) = match action {
            DecoderAction::Play => (0, 0.0, 0),
            DecoderAction::Pause => (1, 0.0, 0),
            DecoderAction::Seek {
                seconds,
                generation,
            } if seconds.is_finite() && seconds >= 0.0 => (2, seconds, generation),
            DecoderAction::Rate(rate) if rate.is_finite() && rate > 0.0 => (3, f64::from(rate), 0),
            DecoderAction::Volume(volume)
                if volume.is_finite() && (0.0..=1.0).contains(&volume) =>
            {
                (4, f64::from(volume), 0)
            }
            DecoderAction::Dispose => {
                self.close();
                return Ok(());
            }
            _ => return Err(AppleError::InvalidSource),
        };
        unsafe {
            nux_video_apple_action(handle.as_ptr(), code, value, generation);
        }
        Ok(())
    }
    pub fn clock(&self) -> Option<crate::scene::MediaClock> {
        let handle = self.handle?;
        let (mut generation, mut seconds, mut rate, mut playing) = (0, 0.0, 0.0, false);
        let valid = unsafe {
            nux_video_apple_clock(
                handle.as_ptr(),
                &mut generation,
                &mut seconds,
                &mut rate,
                &mut playing,
            )
        };
        valid.then_some(crate::scene::MediaClock {
            generation,
            seconds,
            rate,
            playing,
        })
    }
    pub fn poll(&mut self) -> Result<Option<Observation>, AppleError> {
        let handle = self.handle.ok_or(AppleError::Disposed)?;
        let (mut generation, mut time, mut width, mut height) = (0, 0.0, 0, 0);
        let kind = unsafe {
            nux_video_apple_poll(
                handle.as_ptr(),
                &mut generation,
                &mut time,
                &mut width,
                &mut height,
            )
        };
        Ok(match kind {
            0 => None,
            1 => Some(Observation::Ready {
                generation,
                duration: time,
            }),
            2 => Some(Observation::Playing(generation)),
            3 => Some(Observation::Ended(generation)),
            4 | 5 => {
                // The budget bounds the texture each frame's RGBA would need.
                (width as usize)
                    .checked_mul(height as usize)
                    .and_then(|n| n.checked_mul(4))
                    .filter(|&n| n > 0 && n <= self.max_frame_bytes)
                    .ok_or(AppleError::FrameTooLarge)?;
                let buffer =
                    NonNull::new(unsafe { nux_video_apple_take_pixel_buffer(handle.as_ptr()) })
                        .ok_or(AppleError::DecodeFailed)?;
                let frame = Frame {
                    generation,
                    pts: time,
                    width,
                    height,
                    pixels: FramePixels::PixelBuffer(PixelBuffer {
                        buffer,
                        width,
                        height,
                    }),
                };
                Some(if kind == 5 {
                    Observation::SelectedSeekFrame(frame)
                } else {
                    Observation::Frame(frame)
                })
            }
            _ => return Err(AppleError::DecodeFailed),
        })
    }
    /// Apply queued runtime intent, then process at most one observation. The
    /// caller uploads any returned frame into the scene's persistent factory.
    pub fn tick(&mut self, playback: &mut Playback) -> Result<Option<Frame>, AppleError> {
        if let Some(handle) = self.handle {
            let flags = unsafe { nux_video_apple_audio_status(handle.as_ptr()) };
            // An entire interruption may occur while the host's render loop is
            // stopped. Preserve its end edge so a still-requested play retries.
            if flags & 10 != 0 {
                for action in playback.update_suspension(SuspensionReason::Interruption, true) {
                    self.apply(action)?;
                }
            }
            if flags & 2 != 0 {
                playback
                    .enqueue(Command::Pause)
                    .map_err(|_| AppleError::DecodeFailed)?;
                for action in playback.drain_actions() {
                    self.apply(action)?;
                }
            }
            for action in playback.update_suspension(SuspensionReason::Interruption, flags & 1 != 0)
            {
                self.apply(action)?;
            }
            if flags & 4 != 0 {
                playback.observed_play_blocked(playback.generation());
            }
        }
        for action in playback.drain_actions() {
            self.apply(action)?;
        }
        if self.handle.is_none() {
            return Ok(None);
        }
        let observation = match self.poll() {
            Ok(value) => value,
            Err(error) => {
                playback.failed(playback.generation());
                self.close();
                return Err(error);
            }
        };
        let actions = match observation {
            Some(Observation::Ready {
                generation,
                duration,
            }) => playback.opened(generation, duration),
            Some(Observation::Playing(generation)) => {
                playback.observed_playing(generation);
                Vec::new()
            }
            Some(Observation::Ended(generation)) => playback.ended(generation),
            Some(Observation::SelectedSeekFrame(frame) | Observation::Frame(frame)) => {
                return Ok(Some(frame));
            }
            None => Vec::new(),
        };
        for action in actions {
            self.apply(action)?;
        }
        Ok(None)
    }
    pub fn close(&mut self) {
        if let Some(handle) = self.handle.take() {
            unsafe {
                nux_video_apple_close(handle.as_ptr());
            }
        }
    }
}
impl Drop for ApplePlayer {
    fn drop(&mut self) {
        self.close();
    }
}

/// Headless qualification helper. App hosts already drive their own main loop.
pub fn pump_run_loop(seconds: f64) -> Result<(), AppleError> {
    if !unsafe { nux_video_apple_is_main_thread() } {
        return Err(AppleError::MainThreadRequired);
    }
    if !seconds.is_finite() || !(0.0..=0.1).contains(&seconds) {
        return Err(AppleError::InvalidSource);
    }
    unsafe {
        nux_video_apple_pump(seconds);
    }
    Ok(())
}

impl crate::scene::Decoder for ApplePlayer {
    type Error = AppleError;
    fn close(&mut self) -> Result<(), Self::Error> {
        ApplePlayer::close(self);
        Ok(())
    }
    fn clock(&self) -> Option<crate::scene::MediaClock> {
        ApplePlayer::clock(self)
    }
    fn apply(&mut self, action: DecoderAction) -> Result<(), Self::Error> {
        ApplePlayer::apply(self, action)
    }
    fn tick(&mut self, playback: &mut Playback) -> Result<Option<Frame>, Self::Error> {
        ApplePlayer::tick(self, playback)
    }
}
