//! Settings and requests shared between the UI and the video pipeline:
//! HDR tone mapping, hardware decoding, the size frames are needed at, the
//! audio delay, and full-size copies of recent frames for screenshots.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use ffmpeg_next as ffmpeg;

use crate::VideoFrame;
use crate::hdr::ToneMapping;
use crate::hw::HwDevice;

/// Decoded frames kept for screenshots: enough to cover the frames queued
/// ahead of the one on screen (the sink's frame channel, the UI's queue,
/// and a few libplacebo holds back).
pub(crate) const RECENT_FRAMES: usize = 20;

/// The furthest the sound can be moved from the picture, either way, in
/// milliseconds. The packet queues are sized to hold this much video.
pub const MAX_AUDIO_DELAY_MS: i64 = 5_000;

/// How video smaller than HD (DVDs, SD files) is enlarged to the size it's
/// shown at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Upscaling {
    /// Shown at its own size, and stretched when drawn.
    #[default]
    Standard,
    /// Enlarged to the size shown with a sharper filter (libplacebo's
    /// EWA Lanczos, with debanding, on the GPU; else swscale's Lanczos).
    HighQuality,
}

/// Shared between the UI (which changes settings) and the video threads
/// (which pick changes up at the next frame or segment).
#[derive(Debug)]
pub struct VideoControl {
    tone_mapping: Mutex<ToneMapping>,
    /// Bumped whenever the conversion must be rebuilt (tone mapping or
    /// output size changed).
    version: AtomicU64,
    hardware_decoding: AtomicBool,
    /// [`Upscaling`], as its index.
    upscaling: AtomicU8,
    /// Largest size frames are shown at, in device pixels, as `w << 32 | h`;
    /// 0: no limit.
    output_size: AtomicU64,
    /// How much later than the picture the sound is heard, in milliseconds
    /// (negative: earlier).
    audio_delay_ms: AtomicI64,
    /// Recent decoded frames by 90 kHz PTS, while frames are shown scaled
    /// down (otherwise what's on screen is already full size).
    recent: Mutex<VecDeque<(i64, Recent)>>,
    /// The GPU's video decoder, made when first wanted.
    vaapi: OnceLock<Option<HwDevice>>,
    /// Vulkan for libplacebo: derived from `vaapi` if there is one, so it
    /// can read decoded frames in place.
    vulkan: OnceLock<Option<HwDevice>>,
}

/// A decoded frame and what it needs to be converted again.
struct Recent {
    frame: ffmpeg::frame::Video,
    peak: Option<f32>,
}

impl std::fmt::Debug for Recent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recent").finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl VideoControl {
    pub fn new(tone_mapping: ToneMapping, hardware_decoding: bool) -> Arc<Self> {
        Arc::new(Self {
            tone_mapping: Mutex::new(tone_mapping),
            version: AtomicU64::new(0),
            hardware_decoding: AtomicBool::new(hardware_decoding),
            upscaling: AtomicU8::new(Upscaling::Standard as u8),
            output_size: AtomicU64::new(0),
            audio_delay_ms: AtomicI64::new(0),
            recent: Mutex::new(VecDeque::new()),
            vaapi: OnceLock::new(),
            vulkan: OnceLock::new(),
        })
    }

    pub fn set_tone_mapping(&self, settings: ToneMapping) {
        let mut current = lock(&self.tone_mapping);
        if *current != settings {
            *current = settings;
            self.version.fetch_add(1, Ordering::Release);
        }
    }

    pub fn tone_mapping(&self) -> ToneMapping {
        *lock(&self.tone_mapping)
    }

    /// Decode on the GPU (VA-API) where possible. Applies from the next
    /// segment (seek, title change).
    pub fn set_hardware_decoding(&self, on: bool) {
        self.hardware_decoding.store(on, Ordering::Release);
    }

    pub fn hardware_decoding(&self) -> bool {
        self.hardware_decoding.load(Ordering::Acquire)
    }

    /// Applies from the next frame.
    pub fn set_upscaling(&self, upscaling: Upscaling) {
        if self.upscaling.swap(upscaling as u8, Ordering::AcqRel) != upscaling as u8 {
            self.version.fetch_add(1, Ordering::Release);
        }
    }

    pub fn upscaling(&self) -> Upscaling {
        match self.upscaling.load(Ordering::Acquire) {
            1 => Upscaling::HighQuality,
            _ => Upscaling::Standard,
        }
    }

    /// The most pixels the video is shown at (`None`: no limit). Frames are
    /// scaled down to fit, which keeps 4K video cheap to draw in a window.
    pub fn set_output_size(&self, size: Option<(u32, u32)>) {
        let packed = size.map_or(0, |(w, h)| u64::from(w) << 32 | u64::from(h));
        if self.output_size.swap(packed, Ordering::AcqRel) != packed {
            self.version.fetch_add(1, Ordering::Release);
        }
    }

    pub(crate) fn output_size(&self) -> Option<(u32, u32)> {
        match self.output_size.load(Ordering::Acquire) {
            0 => None,
            v => Some(((v >> 32) as u32, v as u32)),
        }
    }

    /// Hear the sound `ms` later than the picture it belongs to (negative:
    /// earlier), up to [`MAX_AUDIO_DELAY_MS`]. Applies at once: the picture
    /// skips ahead or waits to match.
    pub fn set_audio_delay(&self, ms: i64) {
        self.audio_delay_ms.store(
            ms.clamp(-MAX_AUDIO_DELAY_MS, MAX_AUDIO_DELAY_MS),
            Ordering::Release,
        );
    }

    pub fn audio_delay_ms(&self) -> i64 {
        self.audio_delay_ms.load(Ordering::Acquire)
    }

    /// The audio delay in stream time (90 kHz) at `speed`: what to add to
    /// the time heard to get the time to show.
    pub(crate) fn audio_delay_ticks(&self, speed: f32) -> i64 {
        (self.audio_delay_ms() as f64 * 90.0 * f64::from(speed)) as i64
    }

    /// The VA-API device (`None`: no GPU decoder).
    pub(crate) fn vaapi(&self) -> Option<&HwDevice> {
        self.vaapi.get_or_init(HwDevice::vaapi).as_ref()
    }

    /// The Vulkan device for libplacebo (`None`: no Vulkan).
    pub(crate) fn vulkan(&self) -> Option<&HwDevice> {
        self.vulkan
            .get_or_init(|| {
                self.vaapi()
                    .and_then(HwDevice::derive_vulkan)
                    .or_else(HwDevice::vulkan)
            })
            .as_ref()
    }

    pub(crate) fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    /// Keep a reference to a decoded frame (PTS in 90 kHz) for screenshots.
    pub(crate) fn remember(&self, pts: i64, frame: &ffmpeg::frame::Video, peak: Option<f32>) {
        let mut recent = lock(&self.recent);
        recent.push_back((
            pts,
            Recent {
                frame: frame_ref(frame),
                peak,
            },
        ));
        while recent.len() > RECENT_FRAMES {
            recent.pop_front();
        }
    }

    /// Stop keeping frames (they're shown full size, or playback ended).
    pub(crate) fn forget(&self) {
        lock(&self.recent).clear();
    }

    /// The frame shown at `pts` at full size, if it's still kept (frames
    /// are only kept while shown scaled down). Converted on the CPU: call
    /// it off the UI thread.
    pub fn full_size_frame(&self, pts: i64) -> Option<VideoFrame> {
        let (frame, peak) = {
            let recent = lock(&self.recent);
            let (_, r) = recent.iter().find(|(p, _)| *p == pts)?;
            (frame_ref(&r.frame), r.peak)
        };
        crate::video::full_size(&frame, pts, peak, self.tone_mapping().mapper)
            .inspect_err(|e| tracing::warn!(error = %e, "full-size frame conversion failed"))
            .ok()
    }
}

/// A new reference to `frame`'s buffers (not a copy).
pub(crate) fn frame_ref(frame: &ffmpeg::frame::Video) -> ffmpeg::frame::Video {
    let mut out = ffmpeg::frame::Video::empty();
    // SAFETY: both are valid AVFrames; `out` is empty, as av_frame_ref needs.
    unsafe { ffmpeg::ffi::av_frame_ref(out.as_mut_ptr(), frame.as_ptr()) };
    out
}
